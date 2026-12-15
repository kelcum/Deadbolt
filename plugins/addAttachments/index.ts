import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "AddAttachments",
    description: "Allows you to add new attachments while editing messages",
    authors: [Devs.Lumap],
});
