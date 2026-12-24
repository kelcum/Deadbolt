import { RestAPI } from "@api/RestAPI";

const update = (guildId: string, body: Record<string, Equicord.Json>) => RestAPI.patch<{ muted?: boolean; }>({ url: `/users/@me/guilds/${guildId}/settings`, body });

export const setGuildMuted = (guildId: string, muted: boolean) => update(guildId, { muted });

export const isGuildMuted = (guildId: string) => update(guildId, {}).then(({ body }) => body?.muted === true, () => false);
