import { ApplicationCommandInputType } from "@api/Commands";
import { definePluginSettings, Settings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

interface Release {
    id: string;
    title: string;
    items: string[];
}

const releases: Release[] = [
    {
        id: "2026-12-24",
        title: "Deadbolt on Phoenix",
        items: [
            "Deadbolt runs on Discord Phoenix, with your badges and your plugins.",
            "QuickFind: press Ctrl+Shift+F in any chat, DMs included, to search everything Discord has loaded there.",
            "DeadboltDoctor: type /deadbolt to check on Deadbolt and restore one of its daily backups.",
        ],
    },
];

const settings = definePluginSettings({
    showOnUpdate: {
        description: "Pop up the list of new features once after Deadbolt updates.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    lastSeen: {
        description: "The last update you saw",
        type: OptionType.STRING,
        default: "",
        hidden: true,
    },
});

let showTimer: ReturnType<typeof setTimeout> | undefined;

function open(list: Release[]) {
    settings.store.lastSeen = releases[0].id;
    const modal = openModal({
        title: "What's new in Deadbolt",
        size: "md",
        body: {
            type: "scroll",
            maxHeight: 420,
            gap: 16,
            children: [
                ...list.map(({ title, items }) => ({
                    type: "stack" as const,
                    gap: 8,
                    children: [
                        { type: "text" as const, text: title, weight: 600 },
                        ...items.map(item => ({ type: "text" as const, text: `• ${item}`, size: 14 })),
                    ],
                })),
                { type: "text", text: "Turn this off in the WhatsNew plugin settings, or reopen it any time with /whatsnew.", size: 12, color: "muted" },
            ],
        },
        footer: [{ label: "Got it", action: "close", variant: "primary" }],
        onAction() {
            modal.close();
        },
    });
}

definePlugin({
    name: "WhatsNew",
    description: "Shows what changed in Deadbolt once after each update, so new features don't go unnoticed.",
    tags: ["Utility"],
    authors: [DeadboltDevs.K3],
    enabledByDefault: true,
    settings,

    toolboxActions: {
        "What's new in Deadbolt": () => open(releases),
    },

    commands: [{
        name: "whatsnew",
        description: "See what's new in Deadbolt.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        execute() {
            open(releases);
        },
    }],

    start() {
        const { lastSeen, showOnUpdate } = settings.store;
        const seenAt = releases.findIndex(r => r.id === lastSeen);
        if (!seenAt) return;
        if (showOnUpdate) showTimer = setTimeout(() => {
            if (Settings.plugins.ClientImport.offered) open(releases.slice(0, Math.max(1, seenAt)));
        }, 8000);
        else settings.store.lastSeen = releases[0].id;
    },

    stop() {
        clearTimeout(showTimer);
    },
});
