import { native } from "@api/Native";
import { RestAPI } from "@api/RestAPI";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

interface ProfileResponse {
    user_profile?: { theme_colors?: number[]; };
    guild_member_profile?: { theme_colors?: number[]; };
}

function toHex(color: number): string {
    return (color & 0xffffff).toString(16).padStart(6, "0");
}

async function fetchColors(userId: string, guildId?: string): Promise<string | undefined> {
    const { body } = await RestAPI.get<ProfileResponse>(
        guildId
            ? { url: `/users/${userId}/profile`, query: { guild_id: guildId } }
            : { url: `/users/${userId}/profile` },
    );
    const colors = guildId ? body?.guild_member_profile?.theme_colors : body?.user_profile?.theme_colors;
    if (!Array.isArray(colors) || colors.length < 2 || typeof colors[0] !== "number" || typeof colors[1] !== "number") {
        return undefined;
    }
    return `Primary-color #${toHex(colors[0])}, Secondary-Color #${toHex(colors[1])}`;
}

async function copyColors(userId?: string, guildId?: string): Promise<{ text: string; kind: "success" | "danger" | "warning"; }> {
    if (!userId) return { text: "No user selected.", kind: "warning" };
    try {
        const formatted = await fetchColors(userId, guildId);
        if (!formatted) return { text: "No profile colors found!", kind: "danger" };
        if (native.copyToClipboard?.(formatted)) {
            return { text: "Profile colors copied to clipboard!", kind: "success" };
        }
        return { text: "Error copying profile colors!", kind: "danger" };
    } catch {
        return { text: "Error copying profile colors!", kind: "danger" };
    }
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "CopyProfileColors",
    description: "A plugin to copy people's profile gradient colors to clipboard.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Crxa, EquicordDevs.Cortex, EquicordDevs.Gir0fa],

    start() {
        for (const navId of ["user-context", "user-profile-actions"]) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    icon: "icons/EyeDropper.svg",
                    id: "CopyProfileColors",
                    label: "Copy Profile Colors",
                    async onClick(event) {
                        const result = await copyColors(event.userId);
                        native.showToast?.(result.text, result.kind);
                    },
                }),
                ui.contextMenus.add(navId, {
                    icon: "icons/EyeDropper.svg",
                    id: "CopyServerProfileColors",
                    label: "Copy Server Profile Colors",
                    async onClick(event) {
                        const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
                        if (!guildId) {
                            native.showToast?.("No server selected.", "warning");
                            return;
                        }
                        const result = await copyColors(event.userId, guildId);
                        native.showToast?.(result.text, result.kind);
                    },
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
