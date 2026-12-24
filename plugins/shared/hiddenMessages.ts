import { createStore, get, set } from "@api/DataStore";

const store = createStore("Deadbolt", "hiddenMessages");

export const shareHidden = (plugin: "HideMessages" | "UserFilter" | "MessageLogger", ids: Iterable<string>) => set(plugin, [...ids], store);

export const hiddenBy = async (plugin: "HideMessages" | "UserFilter") => new Set([...await get<string[]>(plugin, store) ?? [], ...await get<string[]>("MessageLogger", store) ?? []]);
