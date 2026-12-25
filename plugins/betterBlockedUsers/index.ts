import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { EquicordDevs } from "@utils/constants";
import { openUserProfile, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

let query = "";
let limit = 25;

const settings = definePluginSettings({
    blockedUsers: {
        type: OptionType.COMPONENT,
        displayName: "Blocked Users",
        render(): Equicord.UiNode {
            const children: Equicord.UiNode[] = [
                { type: "input", id: "blocked-search", action: "search", value: query, placeholder: "Search by name or ID" },
            ];
            const search = query.trim().toLowerCase();
            for (const rel of RelationshipStore.getBlocked()) {
                const id = rel.id ?? rel.user_id ?? rel.user?.id;
                if (!id) continue;
                const user = UserStore.getUser(id) ?? rel.user;
                const name = user?.global_name || user?.username || id;
                if (!`${name} ${user?.username ?? ""} ${id}`.toLowerCase().includes(search)) continue;
                if (children.length > limit) {
                    children.push({ type: "button", id: "more", label: "Show More", action: "more" });
                    break;
                }
                const row: Equicord.UiNode[] = [{ type: "text", text: name, flexGrow: 1 }];
                if (openUserProfile) row.push({
                    type: "button", id: "profile-" + id, label: "Show Profile", action: "profile:" + id, size: "small",
                });
                if (copyToClipboard) row.push({
                    type: "button", id: "copy-" + id, label: "Copy Name", action: "copy:" + id, size: "small",
                });
                children.push({ type: "row", gap: 6, children: row });
            }
            if (children.length === 1) children.push({ type: "text", text: search ? "No matches" : "No blocked users", color: "muted" });
            return { type: "stack", gap: 8, children };
        },
        onAction(action, value) {
            if (action === "search") {
                query = value ?? "";
                limit = 25;
                return;
            }
            if (action === "more") {
                limit += 25;
                return;
            }
            const [verb, id] = action.split(":");
            const rel = RelationshipStore.getRelationship(id);
            if (!rel || rel.type !== 2) return;
            if (verb === "profile") openUserProfile?.(id);
            if (verb === "copy") {
                const user = UserStore.getUser(id) ?? rel.user;
                if (copyToClipboard?.(user?.global_name || user?.username || id)) showToast?.("Copied name", "success");
            }
        },
    },
});

definePlugin({
    name: "BetterBlockedUsers",
    description: "Search blocked users, open profiles and copy names.",
    tags: ["Appearance", "Shortcuts"],
    authors: [EquicordDevs.TheArmagan],
    settings,

    stop() {
        query = "";
        limit = 25;
    },
});
