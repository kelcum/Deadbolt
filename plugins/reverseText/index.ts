import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "ReverseText",
    description: "Adds a /reverse slash command that reverses the given text.",
    tags: ["Fun", "Commands"],
    authors: [DeadboltDevs.K3],
    commands: [
        {
            name: "reverse",
            description: "Reverses the given text.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                {
                    name: "text",
                    description: "The text to reverse.",
                    type: ApplicationCommandOptionType.STRING,
                    required: true,
                }
            ],
            execute: (opts, ctx) => {
                const text = findOption(opts, "text", "");
                const reversed = Array.from(text).reverse().join("");

                sendBotMessage(ctx.channel.id, { content: reversed });
            }
        },
    ]
});
