import { getLegacyUserSetting } from "@api/UserSettings";

interface ProtoFolder {
    guildIds?: string[];
    id?: { value: string | number; };
    name?: { value: string; };
}

export function foldersOf() {
    const current = equicord.userSettings.getSetting("guildFolders", "folders") as ProtoFolder[] | undefined;
    const folders = current?.map(({ id, name, guildIds }) => ({ id: id?.value, name: name?.value, guildIds }))
        ?? (getLegacyUserSetting<Record<string, any>[]>("guild_folders", []) ?? []).map(({ id, name, guild_ids }) => ({ id, name, guildIds: guild_ids }));
    return folders.filter(({ id, guildIds }) => id != null && guildIds?.length)
        .map(({ id, name, guildIds }) => ({ id: String(id), name: name || `Folder ${id}`, guildIds: (guildIds as string[]).map(String) }));
}
