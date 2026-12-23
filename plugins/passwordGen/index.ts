import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { DeadboltDevs } from "@utils/constants";
import { randomBytes } from "@utils/native";
import definePlugin from "@utils/types";

const LOWER = "abcdefghijklmnopqrstuvwxyz";
const UPPER = LOWER.toUpperCase();
const DIGITS = "0123456789";
const SYMBOLS = "!@#$%^&*()-_=+[]{}";

definePlugin({
    name: "PasswordGen",
    description: "Adds a /genpass slash command that generates a random password (shown only to you).",
    tags: ["Utility", "Commands"],
    authors: [DeadboltDevs.K3],
    commands: [
        {
            name: "genpass",
            description: "Generates a random password, shown only to you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                {
                    name: "length",
                    description: "Password length. Defaults to 16.",
                    type: ApplicationCommandOptionType.INTEGER,
                },
                {
                    name: "symbols",
                    description: "Include symbols. Defaults to true.",
                    type: ApplicationCommandOptionType.BOOLEAN,
                }
            ],
            execute: (opts, ctx) => {
                const length = Math.max(4, Math.min(128, findOption(opts, "length", 16)));
                const useSymbols = findOption(opts, "symbols", true);

                const pool = LOWER + UPPER + DIGITS + (useSymbols ? SYMBOLS : "");
                const limit = 256 - 256 % pool.length;
                const picks: number[] = [];
                while (picks.length < length) picks.push(...randomBytes!(length).filter(byte => byte < limit));
                const password = picks.slice(0, length).map(pick => pool[pick % pool.length]).join("");

                sendBotMessage(ctx.channel.id, {
                    content: `🔐 \`${password}\`\n_This message is only visible to you, and was never sent to the channel._`,
                });
            }
        },
    ]
});
