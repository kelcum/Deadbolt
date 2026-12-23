import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "CoinFlip",
    description: "Adds a /coinflip slash command that flips a coin.",
    tags: ["Fun", "Commands"],
    authors: [DeadboltDevs.K3],
    commands: [
        {
            name: "coinflip",
            description: "Flips a coin.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute: (_, ctx) => {
                const result = Math.random() < 0.5 ? "Heads" : "Tails";
                sendBotMessage(ctx.channel.id, {
                    content: `🪙 **${result}**`,
                });
            }
        },
    ]
});
