import { native } from "@api/Native";
import { RestAPI } from "@api/RestAPI";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let removeBtn: (() => void) | undefined;

function isForumOrPost(ch: Record<string, any> | undefined): boolean {
    if (!ch) return false;
    const type = Number(ch.type);
    if (type === 15 || type === 16) return true;
    if ((type === 11 || type === 12) && typeof ch.parent_id === "string") {
        const parent = stores.channel(ch.parent_id);
        const parentType = Number(parent?.type);
        if (parentType === 15 || parentType === 16) return true;
    }
    return false;
}

async function jumpToTop(channelId?: string, guildId?: string) {
    if (!channelId) throw new Error("Open a channel before jumping to its first message.");
    if (!native.openExternal) throw new Error("Opening Discord links is unavailable on this build.");
    const ch = stores.channel(channelId);
    if (isForumOrPost(ch)) {
        throw new Error("Jump to Top is not available on forum channels or forum posts.");
    }
    let first: string | undefined;
    try {
        const { body } = await RestAPI.get<{ id: string; }[]>({
            url: `/channels/${channelId}/messages`,
            query: { after: "0", limit: 1 },
        });
        first = Array.isArray(body) ? body[0]?.id : undefined;
    } catch {
        // Fallback to Discord's instant top snowflake (channelId) matching upstream
    }
    const targetMessageId = first || channelId;
    let guild = guildId || ch?.guild_id;
    if (!guild) {
        try {
            const { body: chData } = await RestAPI.get<{ guild_id?: string | null; }>({ url: `/channels/${channelId}` });
            if (typeof chData?.guild_id === "string" && chData.guild_id) guild = chData.guild_id;
        } catch {
            // DM or unreachable channel
        }
    }
    native.openExternal(`discord://-/channels/${guild || "@me"}/${channelId}/${targetMessageId}`);
}

function showError(error: unknown) {
    native.showToast?.(error instanceof Error ? error.message : String(error), "warning");
}

definePlugin({
    name: "JumpToTop",
    description: "Adds a button to jump to the first message in a channel",
    tags: ["Chat", "Utility"],
    authors: [Devs.Kaerion],

    start() {
        removeBtn = ui.headerBar.add("jump-to-top", {
            location: "channeltoolbar",
            icon: "icons/ChevronLargeUp.svg",
            tooltip: "Jump to Top",
            onClick: ({ channelId, guildId }) => jumpToTop(channelId, guildId).catch(showError),
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },
});
