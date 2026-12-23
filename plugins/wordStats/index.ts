import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "WordStats",
    description: "Adds a /wordstats slash command that counts words, characters and sentences in a block of text.",
    tags: ["Utility", "Commands"],
    authors: [DeadboltDevs.K3],
    commands: [
        {
            name: "wordstats",
            description: "Counts words, characters and sentences in text.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                {
                    name: "text",
                    description: "The text to analyze.",
                    type: ApplicationCommandOptionType.STRING,
                    required: true,
                }
            ],
            execute: (opts, ctx) => {
                const text = findOption(opts, "text", "");
                const words = text.trim().split(/\s+/).filter(Boolean);
                const sentences = text.split(/[.!?]+/).map(s => s.trim()).filter(Boolean);
                const chars = Array.from(text).length;
                const charsNoSpaces = Array.from(text.replace(/\s/g, "")).length;

                sendBotMessage(ctx.channel.id, {
                    content: `📊 Words: **${words.length}** · Characters: **${chars}** (${charsNoSpaces} without spaces) · Sentences: **${sentences.length}**`,
                });
            }
        },
    ]
});
