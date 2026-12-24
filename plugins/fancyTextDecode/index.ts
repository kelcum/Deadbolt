import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const SMALL_CAPS = "ᴀʙᴄᴅᴇꜰɢʜɪᴊᴋʟᴍɴᴏᴘǫʀꜱᴛᴜᴠᴡʏᴢ";
const SMALL_PLAIN = "abcdefghijklmnopqrstuvwyz";
const EXTRA: Record<string, string> = Object.fromEntries([...SMALL_CAPS].map((c, i) => [c, SMALL_PLAIN[i]]));
const FANCY_RE = /[\u{1D400}-\u{1D7FF}！-～①-⓿\u{1F130}-\u{1F189}℀-⅏]/gu;
const ZALGO_RE = /\p{M}{3}/u;
const MARK_RE = /\p{M}+/gu;
const SMALL_RE = new RegExp(`[${SMALL_CAPS}]`, "g");

const settings = definePluginSettings({
    minChanged: {
        type: OptionType.NUMBER,
        description: "How many fancy characters a message needs before the plain version shows.",
        default: 3,
    }
});

function decode(content: string) {
    let changed = 0;
    const plain = (ZALGO_RE.test(content) ? content.normalize("NFD").replace(MARK_RE, () => (changed++, "")) : content)
        .replace(SMALL_RE, c => (changed++, EXTRA[c]))
        .replace(FANCY_RE, c => {
            const normal = c.normalize("NFKC");
            if (normal !== c) changed++;
            return normal;
        });
    return changed >= settings.store.minChanged && plain !== content ? plain : null;
}

definePlugin({
    name: "FancyTextDecode",
    description: "Shows a plain version under messages written in fancy Unicode letters, small caps, fullwidth or glitchy zalgo text.",
    tags: ["Accessibility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    renderMessageAccessory({ message }) {
        const plain = decode(message.content ?? "");
        return plain && { type: "text", text: `Plain text: ${plain}`, size: 13, color: "muted" };
    },
});
