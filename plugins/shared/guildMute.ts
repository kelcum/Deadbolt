import { RestAPI } from "@api/RestAPI";

const update = (guildId: string, body: Record<string, Equicord.Json>) => RestAPI.patch<{ muted?: boolean; }>({ url: `/users/@me/guilds/${guildId}/settings`, body });

export const setGuildMuted = (guildId: string, muted: boolean) => update(guildId, { muted });

export const setGuildSilenced = (guildId: string, silent: boolean) => update(guildId, {
    muted: silent,
    mute_config: silent ? { selected_time_window: -1, end_time: null } : null,
    suppress_everyone: silent,
    suppress_roles: silent,
});

export const isGuildMuted = (guildId: string) => update(guildId, {}).then(({ body }) => body?.muted === true, () => false);
