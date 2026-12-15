import { Devs } from "../shared/constants";


const { definePlugin } = equicord;

definePlugin({
    name: "NoUnblockToJump",
    description: "Allows you to jump to messages of blocked or ignored users and likely spammers without unblocking them",
    tags: ["Utility"],
    authors: [Devs.Rini],
});
