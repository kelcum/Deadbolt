export const PROFILE_HISTORY_KEY = "ProfileHistory_changes";

export interface Change {
    field: "username" | "globalName" | "avatar";
    from: string | null;
    to: string | null;
    at: number;
}

export type Changes = Record<string, Change[]>;
