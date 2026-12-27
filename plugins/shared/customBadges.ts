import * as DataStore from "@api/DataStore";

export const BADGE_CACHE_KEY = "deadbolt-badges";

export interface CustomBadge {
    id: string;
    users: string[];
    name: string;
    shared?: string[];
    pair?: string;
    colors?: string[];
}

export const loadCustomBadges = async () => (await DataStore.get<{ custom: CustomBadge[]; }>(BADGE_CACHE_KEY))?.custom ?? [];
