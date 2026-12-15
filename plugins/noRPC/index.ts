import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "NoRPC",
    description: "Disables Discord's RPC server.",
    tags: ["Privacy", "Servers"],
    authors: [Devs.Cyn],
});
