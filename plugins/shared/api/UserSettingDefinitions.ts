export interface UserSettingDefinition<T> {
    getSetting(): T;
    updateSetting(value: T | ((old: T) => T)): Promise<void>;
    userSettingDefinitionsAPIGroup: string;
    userSettingDefinitionsAPIName: string;
}

let cache: Record<string, UserSettingDefinition<any>> | undefined;
const records = () => cache ??= Object.fromEntries(
    equicord.userSettings.definitions().map(({ group, name }) => [`${group}.${name}`, {
        getSetting: () => equicord.userSettings.getSetting(group, name),
        updateSetting: value => equicord.userSettings.updateSetting(group, name, value),
        userSettingDefinitionsAPIGroup: group,
        userSettingDefinitionsAPIName: name,
    } satisfies UserSettingDefinition<any>])
);

export const UserSettingsDefinitions = new Proxy({} as Record<string, UserSettingDefinition<any>>, {
    get: (_, key) => records()[key as string],
    has: (_, key) => key in records(),
    ownKeys: () => Reflect.ownKeys(records()),
    getOwnPropertyDescriptor: (_, key) => Reflect.getOwnPropertyDescriptor(records(), key),
});

export function getUserSettingDefinition<T = any>(group: string, name: string): UserSettingDefinition<T> | undefined {
    return records()[`${group}.${name}`];
}

export function getUserSettingDefinitionLazy<T = any>(group: string, name: string): UserSettingDefinition<T> {
    return {
        getSetting: () => equicord.userSettings.getSetting(group, name),
        updateSetting: value => equicord.userSettings.updateSetting(group, name, value),
        userSettingDefinitionsAPIGroup: group,
        userSettingDefinitionsAPIName: name,
    };
}
