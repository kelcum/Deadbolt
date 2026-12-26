import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { GuildStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

function isCopyServerInfoRow(item: Equicord.ContextMenuRow | null | undefined): boolean {
    if (!item || typeof item !== "object") return false;
    const id = typeof item.id === "string" ? item.id.toLowerCase() : "";
    const label = typeof item.label === "string" ? item.label.trim().toLowerCase() : "";
    return id === "copy-server-info" || id.includes("copy-server-info") || label === "copy server info";
}

function buildFallbackItems(guildId: string): Equicord.ContextMenuRow[] {
    const guild = GuildStore.getGuild(guildId);
    const items: Equicord.ContextMenuRow[] = [
        {
            id: "vc-flatten-copy-server-id",
            label: "Copy Server ID",
            icon: "icons/Id.svg",
            onClick() {
                if (copyToClipboard?.(guildId)) showToast?.("Copied Server ID.", "success");
            },
        },
    ];
    if (guild?.name) {
        items.push({
            id: "vc-flatten-copy-server-name",
            label: "Copy Server Name",
            icon: "icons/Copy.svg",
            onClick() {
                if (copyToClipboard?.(String(guild.name))) showToast?.("Copied Server Name.", "success");
            },
        });
    }
    if (guild?.vanity_url_code) {
        items.push({
            id: "vc-flatten-copy-server-link",
            label: "Copy Server Link",
            icon: "icons/Link.svg",
            onClick() {
                if (copyToClipboard?.(`https://discord.gg/${guild.vanity_url_code}`)) {
                    showToast?.("Copied Server Link.", "success");
                }
            },
        });
    }
    return items;
}

function flattenList(items: Equicord.ContextMenuRow[], guildId?: string): boolean {
    let changed = false;
    for (let i = 0; i < items.length; i++) {
        const item = items[i];
        if (!isCopyServerInfoRow(item)) continue;
        if (Array.isArray(item.children) && item.children.length > 0) {
            items.splice(i, 1, ...item.children.map(child => ({ ...child })));
            i += item.children.length - 1;
            changed = true;
        } else if (guildId) {
            const replacement = buildFallbackItems(guildId);
            items.splice(i, 1, ...replacement);
            i += replacement.length - 1;
            changed = true;
        }
    }
    return changed;
}

const patchGuildMenu: NavContextMenuPatchCallback = (children, { guildId }) => {
    for (let i = 0; i < children.length; i++) {
        const entry = children[i];
        if (Array.isArray(entry)) {
            flattenList(entry, guildId);
        } else if (isCopyServerInfoRow(entry)) {
            if (Array.isArray(entry?.children) && entry.children.length > 0) {
                children.splice(i, 1, ...entry.children.map(child => ({ ...child })));
                i += entry.children.length - 1;
            } else if (guildId) {
                const replacement = buildFallbackItems(guildId);
                children.splice(i, 1, ...replacement);
                i += replacement.length - 1;
            }
        }
    }
};

definePlugin({
    name: "FlattenCopyServerInfo",
    description: "Moves the Copy Server Info submenu items back into the server context menu.",
    tags: ["Utility"],
    authors: [Devs.thororen],

    contextMenus: {
        "guild-context": patchGuildMenu,
        "guild-header-popout": patchGuildMenu,
    },
});
