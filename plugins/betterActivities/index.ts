const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, styles } = equicord;

const SLOT_ID = "better-activities";
const STYLE_ID = "better-activities-style";
const BETTER_ACTIVITIES_CSS = `.vc-bactivities-row {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    margin-left: 5px;
    text-align: center;
    gap: 3px;
}

.vc-bactivities-icon {
    height: var(--icon-size);
    width: var(--icon-size);
}

.vc-bactivities-icon img {
    width: var(--icon-size);
    height: var(--icon-size);
    object-fit: cover;
    border-radius: 50%;
}

.vc-bactivities-activity-tooltip {
    padding: 1px;
}

.vc-bactivities-caret-left,
.vc-bactivities-caret-right {
    color: #ddd;
}

.vc-bactivities-caret-left {
    transform: rotate(90deg);
}

.vc-bactivities-caret-right {
    transform: rotate(-90deg);
}

.vc-bactivities-controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 5px;
    background: var(--background-base-lower-alt);
    border-radius: 3px;
    flex: 1 0;
    margin-top: 10px;
    background-color: var(--user-profile-overlay-background);
}

.vc-bactivities-controls .vc-bactivities-controls-carousel {
    display: flex;
    align-items: center;
}

.vc-bactivities-controls .vc-bactivities-controls-carousel .vc-bactivities-controls-dot {
    margin: 0 4px;
    width: 10px;
    cursor: pointer;
    height: 10px;
    border-radius: 100px;
    background: var(--interactive-muted);
    transition: background 0.3s;
    opacity: 0.6;
}

.vc-bactivities-controls .vc-bactivities-controls-carousel .vc-bactivities-controls-dot.vc-bactivities-controls-selected {
    opacity: 1;
    background: var(--dot-color, var(--brand-500));
}

.vc-bactivities-controls-tooltip {
    --background-floating: var(--background-secondary-alt);
}`;

const ACTIVITY_TYPE_LABELS: Record<number, string> = {
    0: "Playing",
    1: "Streaming",
    2: "Listening to",
    3: "Watching",
    5: "Competing in",
};

let running = false;
let removeMemberSlot: (() => void) | null = null;
let removeProfileSlot: (() => void) | null = null;
let removeStyle: (() => void) | null = null;

function resolveActivityAssetUrl(activity: Record<string, any>): string | null {
    const assets = activity?.assets;
    const raw = typeof assets?.large_image === "string" && assets.large_image
        ? assets.large_image
        : typeof assets?.small_image === "string" && assets.small_image
            ? assets.small_image
            : "";
    if (!raw) return null;
    if (raw.startsWith("mp:")) {
        const url = `https://media.discordapp.net/${raw.replace(/^mp:/, "")}`;
        if (!settings.store.renderGifs && /\.gif(\?|$)/i.test(url)) return null;
        return url;
    }
    if (raw.startsWith("spotify:")) {
        const hash = raw.split(":")[1];
        return hash ? `https://i.scdn.co/image/${hash}` : null;
    }
    if (activity?.application_id) {
        return `https://cdn.discordapp.com/app-assets/${activity.application_id}/${raw}.png`;
    }
    return null;
}

function getFormattedActivities(userId: string, skipBots = false): string[] {
    if (skipBots && userId && stores.user(userId)?.bot) return [];
    const pres = userId ? stores.presence(userId) : undefined;
    let acts: any[] = Array.isArray(pres?.activities) ? [...pres.activities] : [];
    if (!acts.length && userId && userId === String(stores.me()?.id ?? "")) {
        const selfStatus = stores.status();
        if (Array.isArray(selfStatus?.activities)) acts = [...selfStatus.activities];
    }
    // Upstream excludes Custom Status (type 4) from activity icons and popout activity lists
    acts = acts.filter(a => a != null && Number(a.type) !== 4);
    if (settings.store.removeGameActivityStatus) {
        acts = acts.filter(a => Number(a?.type) !== 0);
    }
    if (settings.store.specialFirst) {
        const isSpecial = (a: any) => {
            const name = String(a?.name ?? "").toLowerCase();
            return name === "spotify" || name === "twitch" || Number(a?.type) === 1 || Number(a?.type) === 2;
        };
        acts.sort((a, b) => Number(isSpecial(b)) - Number(isSpecial(a)));
    }
    const seen = new Set<string>();
    return acts.map(a => {
        const prefix = ACTIVITY_TYPE_LABELS[Number(a?.type)] ?? "";
        const title = prefix ? `${prefix} ${a.name}` : String(a.name ?? "Activity");
        const assetUrl = resolveActivityAssetUrl(a);
        const assetTag = assetUrl && !seen.has(assetUrl) ? (seen.add(assetUrl), ` [${assetUrl}]`) : "";
        return `• ${title}${a.details ? ` — ${a.details}` : ""}${a.state ? ` (${a.state})` : ""}${assetTag}`;
    });
}

function syncSlots(): void {
    removeMemberSlot?.();
    removeMemberSlot = null;
    removeProfileSlot?.();
    removeProfileSlot = null;

    if (!running) return;

    if (settings.store.memberList) {
        removeMemberSlot = ui.memberList.add(SLOT_ID, {
            header: true,
            icon: "icons/Activities.svg",
            tooltip: "Show Activity Icons",
            label: "Activity Icons",
            active: true,
            color: "default",
            iconSize: settings.store.iconSize,
            specialFirst: settings.store.specialFirst,
            renderGifs: settings.store.renderGifs,
            removeGameActivityStatus: settings.store.removeGameActivityStatus,
            hideTooltip: settings.store.hideTooltip,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const user = userId ? stores.user(userId) : undefined;
                const displayName = user?.global_name || user?.username || userId || "User";
                const lines = getFormattedActivities(userId, true);
                ui.memberList.update(SLOT_ID, { iconSize: settings.store.iconSize });
                if (!lines.length) {
                    native.showToast?.(`No active activities cached for ${displayName}.`, "info");
                    return;
                }
                ui.modals.alert(`Activities — ${displayName}`, lines.join("\n"));
            },
        });
    }

    if (settings.store.userPopout) {
        removeProfileSlot = ui.profileSections.add(SLOT_ID, {
            icon: "icons/Activities.svg",
            tooltip: `All Activities (${settings.store.allActivitiesStyle})`,
            label: "All Activities",
            active: true,
            color: "brand",
            style: settings.store.allActivitiesStyle,
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const user = userId ? stores.user(userId) : undefined;
                const displayName = user?.global_name || user?.username || userId || "User";
                const lines = getFormattedActivities(userId);
                const nextStyle = settings.store.allActivitiesStyle === "list" ? "carousel" : "list";
                ui.modals.confirm({
                    title: `All Activities — ${displayName}`,
                    body: [
                        lines.length ? lines.join("\n") : `No active activities cached for ${displayName}.`,
                        `\nCurrent layout: ${settings.store.allActivitiesStyle || "carousel"}`,
                    ].join("\n"),
                    confirmText: `Switch to ${nextStyle === "list" ? "List" : "Carousel"}`,
                    onConfirm() {
                        settings.store.allActivitiesStyle = nextStyle;
                        ui.profileSections.update(SLOT_ID, {
                            tooltip: `All Activities (${nextStyle})`,
                            style: nextStyle,
                        });
                        native.showToast?.(`BetterActivities style set to ${nextStyle}.`, "info");
                    },
                });
            },
        });
    }
}

const settings = definePluginSettings({
    memberList: {
        type: OptionType.BOOLEAN,
        description: "Show activity icons in the member list",
        default: true,
        restartNeeded: true,
        onChange: syncSlots,
    },
    iconSize: {
        type: OptionType.SLIDER,
        description: "Size of the activity icons",
        markers: [10, 15, 20],
        default: 15,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { iconSize: val });
        },
    },
    specialFirst: {
        type: OptionType.BOOLEAN,
        description: "Show special activities first (Currently Spotify and Twitch)",
        default: true,
        restartNeeded: false,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { specialFirst: val });
        },
    },
    renderGifs: {
        type: OptionType.BOOLEAN,
        description: "Allow rendering GIFs",
        default: true,
        restartNeeded: false,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { renderGifs: val });
        },
    },
    removeGameActivityStatus: {
        type: OptionType.BOOLEAN,
        description: "Remove game activity icon and status",
        default: false,
        restartNeeded: true,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { removeGameActivityStatus: val });
        },
    },
    divider: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "divider" };
        },
    },
    userPopout: {
        type: OptionType.BOOLEAN,
        description: "Show all activities in the profile popout/sidebar",
        default: true,
        restartNeeded: true,
        onChange: syncSlots,
    },
    hideTooltip: {
        type: OptionType.BOOLEAN,
        description: "Hides activities in various places",
        default: true,
        onChange(val) {
            ui.memberList.update(SLOT_ID, { hideTooltip: val });
        },
    },
    allActivitiesStyle: {
        type: OptionType.SELECT,
        description: "Style for showing all activities",
        options: [
            { default: true, label: "Carousel", value: "carousel" },
            { label: "List", value: "list" },
        ],
        onChange(val) {
            ui.profileSections.update(SLOT_ID, {
                tooltip: `All Activities (${val})`,
                style: val,
            });
        },
    },
});

definePlugin({
    name: "BetterActivities",
    description: "Shows activity icons in the member list and allows showing all activities",
    tags: ["Activity"],
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "ArjixWasTaken", id: "674710789138939916" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, BETTER_ACTIVITIES_CSS);
        syncSlots();
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = null;
        syncSlots();
    },

    commands: [
        {
            name: "activities",
            description: "List all active presence activities for a user",
            usage: "/activities [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const lines = getFormattedActivities(userId);
                if (!lines.length) {
                    messages.sendBotMessage(ctx.channelId, `No active activities cached for ${userId || "?"}.`);
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Activities for ${userId}:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
