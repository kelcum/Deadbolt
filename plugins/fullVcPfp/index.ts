import { registerStyle, unregisterStyle } from "@api/Styles";
import { EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const STYLE_ID = "full-vc-pfp";
const CSS = `
#call-tile-avatar, #call-tile-avatar-*, #tile-avatar-leaf,
#call-tile-avatar-* Avatar > div {
    width: 100%;
    height: 100%;
    border-radius: 0px;
}
#call-tile-avatar-* > node {
    width: 100%;
    height: 100%;
}
#call-tile-avatar::image, #call-tile-avatar-*::image, #tile-avatar-leaf::image {
    border-radius: 0px;
}
`;

definePlugin({
    name: "FullVCPFP",
    description: "Makes avatars take up the entire vc tile",
    tags: ["Appearance", "Voice"],
    authors: [EquicordDevs.mochienya],

    start() {
        registerStyle(STYLE_ID, CSS);
    },

    stop() {
        unregisterStyle(STYLE_ID);
    },
});
