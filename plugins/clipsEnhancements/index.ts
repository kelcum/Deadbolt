const { OptionType, definePlugin, definePluginSettings, native, stores } = equicord;

const settings = definePluginSettings({
    richPresenceTagging: {
        type: OptionType.SELECT,
        description: "When should clips be tagged with the current Rich Presence?",
        options: [
            { label: "Always", value: "always" },
            { label: "Only when beginning or end of activity name matches", value: "whenMatched", default: true },
            { label: "Never", value: "never" },
        ],
    },
    clipsLink: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clips-settings-link",
                icon: "icons/Clips.svg",
                label: "Change FPS and duration options in Clips settings!",
                variant: "primary",
                action: "open-clips",
            };
        },
        onAction(action: string) {
            if (action === "open-clips") {
                native.showToast?.("Open Discord Settings -> Clips to adjust FPS and duration.", "info");
            }
        },
    },
});

function getApplicationId(activityName: string): string | null {
    if (settings.store.richPresenceTagging === "never") return null;

    const me = stores.me();
    const presenceActivities = me?.id ? stores.presence(String(me.id))?.activities : undefined;
    const rawActivities: any[] = Array.isArray(presenceActivities) && presenceActivities.length
        ? presenceActivities
        : (stores.status()?.activities ?? []);

    const validActivities = rawActivities.filter(
        activity => activity && activity.type === 0 && activity.application_id != null,
    );
    if (!validActivities.length) return null;

    const splitName = activityName.trim().split(/\s+/).filter(Boolean);
    if (splitName.length > 0) {
        const first = splitName[0];
        const last = splitName[splitName.length - 1];
        const matchedActivities = validActivities.filter(
            activity => typeof activity.name === "string" && (activity.name.endsWith(last) || activity.name.startsWith(first)),
        );
        if (matchedActivities.length > 0) {
            return String(matchedActivities[0].application_id);
        }
    }

    if (settings.store.richPresenceTagging !== "whenMatched") {
        return validActivities[0]?.application_id != null ? String(validActivities[0].application_id) : null;
    }

    return null;
}

definePlugin({
    name: "ClipsEnhancements",
    description: "Add more Clip FPS and duration options, custom clip length, RPC tagging and more",
    tags: ["Activity", "Media", "Utility"],
    authors: [
        { name: "niko", id: "341377368075796483" },
        { name: "Joona", id: "297410829589020673" },
        { name: "Key", id: "1230319937155760131" },
    ],
    settings,

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (!/\/channels\/\d+\/(?:attachments|messages)(?:\?|$)/.test(req.url)) return;

        const lists = [req.body.files, req.body.attachments];
        for (const list of lists) {
            if (!Array.isArray(list)) continue;
            for (const item of list) {
                if (!item || typeof item !== "object" || !item.is_clip) continue;
                const activityName = String(item.title || item.filename || "");
                const appId = getApplicationId(activityName);
                if (appId) {
                    item.application_id = appId;
                }
            }
        }
    },
});
