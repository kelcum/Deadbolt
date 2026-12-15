import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "NoDevtoolsWarning",
    description: "Disables the 'HOLD UP' banner in the console. As a side effect, also prevents Discord from hiding your token, which prevents random logouts.",
    tags: ["Developers", "Console"],
    authors: [Devs.Ven],
});
