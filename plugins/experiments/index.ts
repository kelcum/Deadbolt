import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { showToast, toggleDevTools } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    toolbarDevMenu: {
        type: OptionType.BOOLEAN,
        description: "Show a developer menu button in the header bar",
        default: false,
    },
});

definePlugin({
    name: "Experiments",
    description: "Enable Access to Experiments & other dev-only features in Discord!",
    tags: ["Developers", "Utility"],
    authors: [Devs.Megu, Devs.Ven, Devs.Nickyux, Devs.BanTheNons, Devs.Nuckyz],
    isVencord: true,
    isModified: true,
    settings,

    renderMessageAccessory({ message }) {
        const text = message.content;
        if (typeof text !== "string" || !text.includes("dev://") || (Number(message.flags) & 4)) return null;
        const plain = text.replace(/\x60{3}[\s\S]*?(?:\x60{3}|$)|\x60[^\x60\n]*\x60|\|\|[\s\S]*?(?:\|\||$)/g, " ");
        const links = /(?:^|\s)(dev:\/\/(experiment|playground)\/([\w-]{1,128})(?:\/([a-zA-Z0-9-]{1,80}))?)(?=\s|[.,!?]?(?:\s|$))/g;
        const seen = new Set<string>();
        const children: Equicord.UiNode[] = [];
        for (const [, url, kind, name, treatment] of plain.matchAll(links)) {
            if (seen.has(url) || Object.hasOwn(Object.prototype, name)) continue;
            if (kind === "playground" && (treatment || !["mana", "payments", "virtual-currency", "nitro", "mfa", "cms", "void"].includes(name))) continue;
            seen.add(url);
            const row: Equicord.UiNode[] = [
                { type: "badge", text: kind === "experiment" ? "Experiment" : "Playground" },
                { type: "text", text: name },
            ];
            if (treatment) row.push({ type: "text", text: "Treatment " + treatment, color: "muted" });
            children.push({ type: "card", children: [{ type: "row", wrap: true, gap: 8, children: row }] });
            if (children.length === 5) break;
        }
        return children.length ? { type: "stack", gap: 4, children } : null;
    },

    headerBarButton: {
        icon: "icons/Wrench.svg",
        render: () => settings.store.toolbarDevMenu ? {
            icon: "icons/Wrench.svg",
            label: "Developer Menu",
            tooltip: "Toggle Phoenix DevTools",
            onClick() {
                if (!toggleDevTools?.()) {
                    showToast?.("DevTools plugin must be enabled to toggle Phoenix DevTools.", "warning");
                }
            },
        } : null,
    },

    settingsAboutComponent() {
        return {
            type: "stack",
            gap: 8,
            children: [
                {
                    type: "notice",
                    color: "danger",
                    text: "Hold on! Experiments are unreleased Discord features. They might not work, break your client, or risk your account. Only change experiments if you know what you are doing.",
                },
                {
                    type: "text",
                    text: "Press Ctrl+Shift+I or use the button below to toggle Phoenix DevTools.",
                    color: "muted",
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "button",
                            id: "open-devtools",
                            label: "Toggle DevTools",
                            icon: "icons/Wrench.svg",
                            variant: "secondary",
                            action: "toggle-devtools",
                        },
                    ],
                },
            ],
        };
    },

    onAboutAction(action) {
        if (action === "toggle-devtools" && !toggleDevTools?.()) {
            showToast?.("DevTools plugin must be enabled to toggle Phoenix DevTools.", "warning");
        }
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data?.user || typeof data.user !== "object") return;
            const flags = Number(data.user.flags ?? 0);
            if ((flags & 1) === 0) {
                data.user.flags = flags | 1;
                return data;
            }
        },
        USER_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            const me = UserStore.getCurrentUser();
            if (me?.id && data.id && data.id !== me.id) return;
            const flags = Number(data.flags ?? 0);
            if ((flags & 1) === 0) {
                data.flags = flags | 1;
                return data;
            }
        },
    },
});
