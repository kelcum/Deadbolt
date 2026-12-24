import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Mark members who joined the server within this many days.",
        markers: [1, 3, 7, 14, 30],
        default: 7,
        stickToMarkers: false,
        onChange: () => { refreshMessageDecorations(); },
    },
});

definePlugin({
    name: "NewJoinerHighlight",
    description: "Tags new messages from members who joined the server recently and shows how long ago they joined.",
    tags: ["Servers", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    renderMessageDecoration({ message }) {
        const joined = Date.parse(message.member?.joined_at);
        if (message.author?.bot || !(Date.now() - joined <= settings.store.days * 86_400_000)) return null;
        return { type: "text", text: `Joined ${fromNow(joined)}`, size: 12, color: "positive" };
    },
});
