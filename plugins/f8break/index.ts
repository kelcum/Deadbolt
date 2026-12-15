import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "F8Break",
    description: "Pause the client when you press F8 with DevTools (+ breakpoints) open.",
    tags: ["Developers", "Shortcuts"],
    authors: [Devs.lewisakura],
});
