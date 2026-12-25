import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { EquicordDevs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin from "@utils/types";

const MAGNET_RE = /magnet:\?[^\s<>"`\\]+/g;

definePlugin({
    name: "RichMagnetLinks",
    description: "Renders magnet links like message links",
    authors: [EquicordDevs.cassie, EquicordDevs.mochienya, EquicordDevs.secp192k1],
    tags: ["Appearance", "Chat"],

    start() {
        addMessageAccessory("RichMagnetLinks", ({ message }) => {
            if (typeof message.content !== "string") return null;
            const links = (message.content.match(MAGNET_RE) ?? []).filter((link: string) =>
                /[?&]xt=urn:[^:&]+:[^&]+/.test(link));
            if (!links.length) return null;
            return {
                type: "row" as const,
                gap: 4,
                wrap: true,
                children: links.map((link: string) => {
                    const filename = new URLSearchParams(link.slice(8)).get("dn") || "unknown filename";
                    return {
                        type: "row" as const,
                        action: link,
                        gap: 4,
                        align: "center" as const,
                        paddingX: 2,
                        radius: 3,
                        background: "#5865f24d",
                        children: [
                            { type: "icon" as const, icon: "icons/Link.svg", size: 14 },
                            { type: "text" as const, text: filename, weight: 500 },
                        ],
                    };
                }),
            };
        }, undefined, ({ action }) => {
            if (action?.startsWith("magnet:?")) openExternal?.(action);
        });
    },

    stop() {
        removeMessageAccessory("RichMagnetLinks");
    },
});
