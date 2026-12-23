import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

function slugify(text: string): string {
    return text
        .normalize("NFKD")
        .replace(/[̀-ͯ]/g, "")
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-+|-+$/g, "");
}

definePlugin({
    name: "Slugify",
    description: "Adds a /slug slash command that converts text into a URL-friendly slug (shown only to you).",
    tags: ["Utility", "Commands"],
    authors: [DeadboltDevs.K3],
    commands: [
        {
            name: "slug",
            description: "Convert text into a URL-friendly slug.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                {
                    name: "text",
                    description: "The text to slugify.",
                    type: ApplicationCommandOptionType.STRING,
                    required: true,
                }
            ],
            execute: (opts, ctx) => {
                const text = findOption(opts, "text", "");
                const slug = slugify(text) || "(empty)";

                sendBotMessage(ctx.channel.id, {
                    content: `\`${slug}\``,
                });
            }
        },
    ]
});
