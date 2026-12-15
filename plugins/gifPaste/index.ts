import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "GifPaste",
    description: "Makes picking a gif in the gif picker insert a link into the chatbox instead of instantly sending it",
    tags: ["Media", "Chat"],
    authors: [Devs.Ven],
});
