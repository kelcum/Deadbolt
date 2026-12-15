import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
    tags: ["Chat"],
    authors: [Devs.Samwich],
});
