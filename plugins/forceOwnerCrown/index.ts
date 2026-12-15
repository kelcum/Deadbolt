import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "ForceOwnerCrown",
    description: "Force the owner crown next to usernames even if the server is large.",
    tags: ["Roles", "Appearance", "Servers"],
    authors: [Devs.D3SOX, Devs.Nickyux],
});
