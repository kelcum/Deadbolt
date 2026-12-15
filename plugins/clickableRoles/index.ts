import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "ClickableRoles",
    description: "Click on roles in user profiles and the member list to see which members have them.",
    tags: ["Appearance", "Roles"],
    authors: [Devs.prism],
});
