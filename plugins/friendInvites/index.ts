const { definePlugin, RestAPI } = equicord;
const { ApplicationCommandInputType, ApplicationCommandOptionType, sendBotMessage } = equicord.commands;

interface FriendInvite {
    code: string;
    expires_at: string;
    uses: number;
    max_uses: number;
}

// Command names cannot hold spaces here, so the rest of the original name is a required choice.
function rest(name: string): Equicord.CommandOption[] {
    return [{ name: "name", description: name, type: ApplicationCommandOptionType.STRING, required: true, choices: [{ name, value: name }] }];
}

definePlugin({
    name: "FriendInvites",
    description: "Create and manage friend invite links via slash commands (/create friend invite, /view friend invites, /revoke friend invites).",
    tags: ["Friends", "Commands"],
    authors: [
        { name: "afn", id: "420043923822608384" },
        { name: "Dziurwa", id: "1001086404203389018" },
    ],
    commands: [
        {
            name: "create",
            description: "Generates a friend invite link.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: rest("friend invite"),
            execute: async (args, ctx) => {
                const { body: invite } = await RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} });

                sendBotMessage(ctx.channel.id, {
                    content: `
                        discord.gg/${invite.code} ·
                        Expires: <t:${Math.round(new Date(invite.expires_at).getTime() / 1000)}:R> ·
                        Max uses: \`${invite.max_uses}\`
                    `.trim().replace(/\s+/g, " ")
                });
            }
        },
        {
            name: "view",
            description: "View a list of all generated friend invites.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: rest("friend invites"),
            execute: async (_, ctx) => {
                const { body: invites } = await RestAPI.get<FriendInvite[]>("/users/@me/invites");
                const friendInviteList = invites.map(i =>
                    `
                    _discord.gg/${i.code}_ ·
                    Expires: <t:${Math.round(new Date(i.expires_at).getTime() / 1000)}:R> ·
                    Times used: \`${i.uses}/${i.max_uses}\`
                    `.trim().replace(/\s+/g, " ")
                );

                sendBotMessage(ctx.channel.id, {
                    content: friendInviteList.join("\n") || "You have no active friend invites!"
                });
            },
        },
        {
            name: "revoke",
            description: "Revokes all generated friend invites.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: rest("friend invites"),
            execute: async (_, ctx) => {
                await RestAPI.del("/users/@me/invites");

                sendBotMessage(ctx.channel.id, {
                    content: "All friend invites have been revoked."
                });
            },
        },
    ]
});
