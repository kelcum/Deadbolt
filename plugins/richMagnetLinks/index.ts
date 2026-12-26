import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { EquicordDevs } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import { openExternal } from "@utils/native";
import definePlugin from "@utils/types";

const MAGNET_RE = /magnet:\?[^\s<>"\x00-\x1f]+/gi;
let generation = 0;

function filename(link: string) {
    return new URLSearchParams(link.slice(8)).get("dn") || "unknown filename";
}

definePlugin({
    name: "RichMagnetLinks",
    description: "Renders magnet links like message links",
    authors: [EquicordDevs.cassie, EquicordDevs.mochienya, EquicordDevs.secp192k1],
    tags: ["Appearance", "Chat"],

    start() {
        const token = ++generation;
        addMessageAccessory("RichMagnetLinks", ({ message }) => {
            if (typeof message.content !== "string") return null;
            const links: string[] = message.content.match(MAGNET_RE) ?? [];
            if (!links.length) return null;
            return {
                type: "row", gap: 4, wrap: true,
                children: links.map((link, i): Equicord.UiNode => ({
                    type: "button", id: "magnet-" + i, label: filename(link), action: link,
                    icon: "icons/Link.svg", size: "small", variant: "secondary",
                })),
            };
        }, undefined, ({ action }) => {
            if (!action || !/^magnet:\?/i.test(action) || token !== generation) return;
            confirmAction({
                title: "Open magnet link?",
                body: "Open " + filename(action) + " in your default torrent client?",
                confirmText: "Open",
                onConfirm() {
                    if (generation === token) openExternal?.(action);
                },
            });
        });
    },

    stop() {
        generation++;
        removeMessageAccessory("RichMagnetLinks");
    },
});
