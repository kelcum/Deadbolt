import type { ProfileBadge } from "@api/Badges";
import { plugins } from "@api/PluginManager";
import { UserStore } from "@api/Stores";
import { openModal } from "@utils/modal";

const CONTRIBUTOR_BADGES = ["deadbolt_contributor_badge", "deadbolt_plugin_creator_badge"];

let modal: Equicord.CustomModalHandle | undefined;

function openContributor(userId: string) {
    const user = UserStore.getUser(userId);
    const made = Object.values(plugins)
        .filter(plugin => !plugin.name.endsWith("API") && plugin.authors.some(author => author.id === userId))
        .sort((a, b) => Number(a.required) - Number(b.required) || a.name.localeCompare(b.name));
    const name = user?.global_name ?? user?.username ?? made[0]?.authors.find(author => author.id === userId)?.name ?? "This person";
    const body: Equicord.UiNode = {
        type: "stack",
        gap: 12,
        minWidth: 0,
        children: [
            {
                type: "row",
                gap: 12,
                align: "center",
                children: [
                    { type: "avatar", userId, name, size: 40 },
                    {
                        type: "text",
                        text: made.length
                            ? `${name} has contributed to ${made.length} ${made.length === 1 ? "plugin" : "plugins"}!`
                            : `${name} has not made any plugins. They likely contributed in other ways!`,
                        flexGrow: 1,
                    },
                ],
            },
            ...(made.length ? [{ type: "scroll" as const, id: "made-plugins", maxHeight: 440, gap: 8, children: made.map(plugin => ({ type: "plugin_card" as const, name: plugin.name })) }] : []),
        ],
    };
    const opened = modal = openModal({
        title: name,
        size: "md",
        body,
        onAction(action) {
            if (action === "back") {
                opened.update({ title: name, size: "md", body });
            } else if (action.startsWith("settings:")) {
                const plugin = action.slice("settings:".length);
                opened.update({
                    title: plugin,
                    size: "lg",
                    body: {
                        type: "stack",
                        gap: 12,
                        children: [
                            { type: "plugin_settings", name: plugin },
                            { type: "button", id: "back", label: "Back", action: "back" },
                        ],
                    },
                });
            }
        },
    });
}

export function openBadge(userId: string, badge: ProfileBadge) {
    modal?.close();
    if (CONTRIBUTOR_BADGES.includes(badge.id)) return openContributor(userId);
    const line = badge.key?.split("\n")[1];
    modal = openModal({
        title: badge.name ?? badge.description ?? "Badge",
        size: "sm",
        body: {
            type: "row",
            gap: 16,
            align: "center",
            children: [
                { type: "image", src: badge.iconSrc!, size: 64, radius: 0, animated: badge.iconSrc!.endsWith(".gif") },
                {
                    type: "stack",
                    gap: 4,
                    flexGrow: 1,
                    minWidth: 0,
                    children: [
                        { type: "text", text: badge.detail ?? badge.description ?? "" },
                        ...(line && line !== badge.detail ? [{ type: "text" as const, size: 12, color: "muted", text: line }] : []),
                    ],
                },
            ],
        },
    });
}

export function closeBadge() {
    modal?.close();
    modal = undefined;
}
