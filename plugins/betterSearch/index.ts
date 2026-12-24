import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const id = /^\d{17,20}$/;
const boolean = /^(true|false)$/i;
const word = /^\S+$/;
const filters = new Map<string, [string, RegExp]>([
    ["includensfw", ["include_nsfw", boolean]],
    ["repliedtomessageid", ["replied_to_message_id", id]],
    ["repliedtouserid", ["replied_to_user_id", id]],
    ["mentionsroleid", ["mentions_role_id", id]],
    ["mentioneveryone", ["mention_everyone", boolean]],
    ["embedtype", ["embed_type", word]],
    ["embedprovider", ["embed_provider", word]],
    ["commandid", ["command_id", id]],
    ["commandname", ["command_name", word]],
    ["slop", ["slop", /^(?:0|[1-9]\d?|100)$/]],
]);

definePlugin({
    name: "BetterSearch",
    description: "Allows you to use channel message search options that aren't normally available",
    authors: [Devs.theo],
    isVencord: true,

    gatewayBefore: {
        "equicord:search-filters"({ content }: { content: string; }) {
            const tokens = content.match(/"(?:\\.|[^"\\])*"?|\S+/g) ?? [];
            const text: string[] = [];
            const params: [string, string][] = [];
            for (let i = 0; i < tokens.length; i++) {
                const token = tokens[i];
                const colon = token.indexOf(":");
                const filter = colon > 0 && filters.get(token.slice(0, colon).toLowerCase());
                const inline = token.slice(colon + 1);
                const value = inline || tokens[i + 1];
                if (!filter || !value || !filter[1].test(value)) {
                    text.push(token);
                    continue;
                }
                if (!inline) i++;
                params.push([filter[0], filter[1] === boolean ? value.toLowerCase() : value]);
            }
            if (params.length) return { content: text.join(" "), filters: params };
        },
    },
});
