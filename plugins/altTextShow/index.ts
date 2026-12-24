import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "AltTextShow",
    description: "Shows the alt text people add to images and videos right under the message, so you don't have to hover to read it.",
    tags: ["Accessibility", "Media"],
    authors: [DeadboltDevs.K3],

    renderMessageAccessory({ message }) {
        const described = (message.attachments ?? []).filter((a: any) => a.description?.trim());
        if (!described.length) return null;
        return {
            type: "stack",
            gap: 2,
            children: described.map((a: any) => ({ type: "text", text: `${described.length > 1 ? a.filename : "Alt text"}: ${a.description}`, size: 13, color: "muted" })),
        };
    },
});
