/*
 * Vencord, a modification for Discord's desktop app
 * Copyright (c) 2022 Vendicated and contributors
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program.  If not, see <https://www.gnu.org/licenses/>.
*/

import "./fixDiscordBadgePadding.css";
import "./deadboltBadge.css";
import "./nullCreatorBadge.css";
import "./avoraCreatorBadge.css";
import "./pluginCreatorBadge.css";
import "./vesperCreatorBadge.css";
import "./vitraCreatorBadge.css";
import "./ruinednzBadge.css";
import "./pauseWhenUnfocused.css";

import { _getBadges, BadgePosition, BadgeRarity, BadgeUserArgs, DirectoryBadge, ProfileBadge } from "@api/Badges";
import ErrorBoundary from "@components/ErrorBoundary";
import { CopyIcon, LinkIcon } from "@components/Icons";
import { openContributorModal } from "@components/settings/tabs";
import { Devs } from "@utils/constants";
import { copyWithToast } from "@utils/discord";
import { Logger } from "@utils/Logger";
import { pluralize, shouldShowContributorBadge, shouldShowEquicordContributorBadge } from "@utils/misc";
import definePlugin from "@utils/types";
import { findByPropsLazy } from "@webpack";
import { ContextMenuApi, Menu, showToast, Tooltip, UserStore } from "@webpack/common";
import avoraCreatorLogo from "file://avoraCreatorLogo.png?base64";
import deadboltCreatorLogo from "file://deadboltCreatorLogo.png?base64";
import nullCreatorLogo from "file://nullCreatorLogo.png?base64";
import ruinednzBadge from "file://ruinednzBadge.png?base64";
import vesperCreatorLogo from "file://vesperCreatorLogo.png?base64";
import vitraCreatorCube from "file://vitraCreatorCube.png?base64";

import Plugins, { PluginMeta } from "~plugins";

import { BadgeDirectoryDetail } from "./BadgeDirectoryDetail";
import { holdsEveryBadge, isBadgeHidden, loadHiddenBadges } from "./hiddenBadges";
import { EquicordDonorModal, EquicordTranslatorModal, VencordDonorModal } from "./modals";
import { loadRequestedBadges, RequestedBadges, requestedBadgesOf } from "./requestedBadges";
import { loadRoleBadges, roleEdit, RoleKey } from "./roleBadges";
import team from "./team.json";

const teamUsers = (key: string) => team.find(b => b.key === key)?.users ?? [];

const owns = (badge: ProfileBadge, args: BadgeUserArgs) => holdsEveryBadge(args.userId) || (badge.shouldShow?.(args) ?? true);

const hideable = (badge: ProfileBadge): ProfileBadge => ({
    ...badge,
    shouldShow: args => owns(badge, args) && !isBadgeHidden(args.userId, badge.id),
});

const DEADBOLT_CREATOR_BADGE_ICON = `data:image/png;base64,${deadboltCreatorLogo}`;
const DEADBOLT_CREATOR_IDS = teamUsers("deadbolt_creator");

const DEADBOLT_CONTRIBUTOR_BADGE_ICON = "data:image/svg+xml;base64," + btoa(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
  <defs>
    <linearGradient id="sil" gradientUnits="userSpaceOnUse" x1="0" y1="18" x2="0" y2="110">
      <stop offset="0" stop-color="#f6f8fa"/>
      <stop offset=".47" stop-color="#d3d9e0"/>
      <stop offset=".53" stop-color="#98a2ae"/>
      <stop offset="1" stop-color="#c9d0d8"/>
    </linearGradient>
    <mask id="m21" maskUnits="userSpaceOnUse" x="0" y="0" width="128" height="128">
      <rect width="128" height="128" fill="#000"/>
      <g transform="translate(12.8 12.8) scale(0.8)">
        <path d="M64 16 L86 62 L64 112 L42 62 Z" fill="#fff"/>
        <polyline points="60,38 68,54 58,64 69,86" fill="none" stroke="#000" stroke-width="3" stroke-linejoin="round" stroke-linecap="round"/>
      </g>
    </mask>
  </defs>
  <circle cx="64" cy="64" r="64" fill="#171a21"/>
  <rect width="128" height="128" fill="url(#sil)" mask="url(#m21)"/>
</svg>`);
const DEADBOLT_CONTRIBUTOR_IDS = teamUsers("deadbolt_contributor");

const NULL_CREATOR_BADGE_ICON = `data:image/png;base64,${nullCreatorLogo}`;
const NULL_CREATOR_IDS = teamUsers("null_creator");

const AVORA_CREATOR_BADGE_ICON = `data:image/png;base64,${avoraCreatorLogo}`;
const AVORA_CREATOR_IDS = teamUsers("avora_creator");

const VESPER_CREATOR_BADGE_ICON = `data:image/png;base64,${vesperCreatorLogo}`;
const VESPER_CREATOR_IDS = teamUsers("vesper_creator");

const VITRA_CREATOR_BADGE_ICON = `data:image/png;base64,${vitraCreatorCube}`;
const VITRA_CREATOR_IDS = teamUsers("vitra_creator");

const RUINEDNZ_BADGE_ICON = `data:image/png;base64,${ruinednzBadge}`;
const RUINEDNZ_IDS = teamUsers("ruinednz");

const PLUGIN_CREATOR_BADGE_ICON = "data:image/svg+xml;base64," + btoa(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
  <defs>
    <linearGradient id="sil" gradientUnits="userSpaceOnUse" x1="0" y1="18" x2="0" y2="110">
      <stop offset="0" stop-color="#f6f8fa"/>
      <stop offset=".47" stop-color="#d3d9e0"/>
      <stop offset=".53" stop-color="#98a2ae"/>
      <stop offset="1" stop-color="#c9d0d8"/>
    </linearGradient>
    <mask id="m22" maskUnits="userSpaceOnUse" x="0" y="0" width="128" height="128">
      <rect width="128" height="128" fill="#000"/>
      <g transform="translate(12.8 12.8) scale(0.8)">
        <polygon points="54.84,34.38 56.89,22.61 71.11,22.61 73.16,34.38 78.46,36.58 88.25,29.71 98.29,39.75 91.42,49.54 93.62,54.84 105.39,56.89 105.39,71.11 93.62,73.16 91.42,78.46 98.29,88.25 88.25,98.29 78.46,91.42 73.16,93.62 71.11,105.39 56.89,105.39 54.84,93.62 49.54,91.42 39.75,98.29 29.71,88.25 36.58,78.46 34.38,73.16 22.61,71.11 22.61,56.89 34.38,54.84 36.58,49.54 29.71,39.75 39.75,29.71 49.54,36.58" fill="#fff"/>
        <circle cx="64" cy="64" r="13" fill="#000"/>
      </g>
    </mask>
  </defs>
  <circle cx="64" cy="64" r="64" fill="#171a21"/>
  <rect width="128" height="128" fill="url(#sil)" mask="url(#m22)"/>
</svg>`);

let deadboltPluginsByAuthor: Map<string, string[]> | undefined;

function getDeadboltPluginsBy(userId: string) {
    if (!deadboltPluginsByAuthor) {
        deadboltPluginsByAuthor = new Map();
        for (const plugin of Object.values(Plugins)) {
            if (!PluginMeta[plugin.name]?.folderName.startsWith("src/deadboltplugins/")) continue;
            for (const { id } of plugin.authors) {
                const key = id.toString();
                if (key === "0") continue;
                const names = deadboltPluginsByAuthor.get(key) ?? [];
                names.push(plugin.name);
                deadboltPluginsByAuthor.set(key, names);
            }
        }
    }
    return deadboltPluginsByAuthor.get(userId) ?? [];
}

const ContributorBadge: ProfileBadge = {
    id: "vencord_contributor_badge",
    description: "Vencord Contributor",
    infoLabel: "Vencord",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=128",
    largeIconSrc: "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=512",
    position: BadgePosition.START,
    shouldShow: ({ userId }) => shouldShowContributorBadge(userId),
    onClick: (_, { userId }) => openContributorModal(UserStore.getUser(userId))
};

const EquicordContributorBadge: ProfileBadge = {
    id: "equicord_contributor_badge",
    description: "Equicord Contributor",
    infoLabel: "Equicord",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: "https://cdn.discordapp.com/emojis/1563740725726683167.webp?size=128",
    largeIconSrc: "https://cdn.discordapp.com/emojis/1563740725726683167.webp?size=512",
    position: BadgePosition.START,
    shouldShow: ({ userId }) => shouldShowEquicordContributorBadge(userId),
    onClick: (_, { userId }) => openContributorModal(UserStore.getUser(userId)),
    props: {
        style: {
            borderRadius: "50%",
            transform: "scale(0.9)"
        }
    },
};

const DEADBOLT_CREATED = "September 23, 2026";

const roleClass = (base: string, key: RoleKey) => roleEdit(key)?.shimmer === false ? `${base} deadbolt-role-still` : base;
const roleTitleStyle = (key: RoleKey) => {
    const colors = roleEdit(key)?.colors;
    return colors ? { backgroundImage: `linear-gradient(100deg, ${colors[0]}, ${colors[1]} 45%, #fff 55%, ${colors[0]})` } : undefined;
};

function AnimatedDeadboltCreatorBadge() {
    return (
        <Tooltip
            text={
                <div className={roleClass("deadbolt-creator-tip", "owner")}>
                    <div className="deadbolt-creator-tip-title" style={roleTitleStyle("owner")}>{DeadboltCreatorBadge.name}</div>
                    <div className="deadbolt-creator-tip-sub">{roleEdit("owner")?.subtitle ?? `Forged ${DEADBOLT_CREATED}`}</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className={roleClass("deadbolt-creator-badge", "owner")}
                    role="img"
                    aria-label={DeadboltCreatorBadge.name}
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                >
                    <img src={DeadboltCreatorBadge.iconSrc} alt="" draggable={false} />
                </span>
            )}
        </Tooltip>
    );
}

const DeadboltCreatorBadge: ProfileBadge = {
    id: "deadbolt_creator_badge",
    description: "Deadbolt Creator",
    key: "Deadbolt Creator",
    name: "Deadbolt Creator",
    detail: "Created Deadbolt, a cold, no-frills fork of Equicord.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: DEADBOLT_CREATOR_BADGE_ICON,
    largeIconSrc: DEADBOLT_CREATOR_BADGE_ICON,
    obtainedAt: "2026-09-23T12:00:00.000Z",
    component: AnimatedDeadboltCreatorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => DEADBOLT_CREATOR_IDS.includes(userId),
};

const VESPER_CREATED = "October 7, 2026";
const VITRA_CREATED = "October 7, 2026";

function AnimatedVesperCreatorBadge() {
    return (
        <Tooltip
            text={
                <div className="deadbolt-creator-tip">
                    <div className="vesper-creator-tip-title">Vesper Creator</div>
                    <div className="deadbolt-creator-tip-sub">Rose {VESPER_CREATED}</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className="vesper-creator-badge"
                    role="img"
                    aria-label="Vesper Creator"
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                >
                    <img src={VESPER_CREATOR_BADGE_ICON} alt="" draggable={false} />
                    <span className="vesper-creator-star" />
                </span>
            )}
        </Tooltip>
    );
}

const VesperCreatorBadge: ProfileBadge = {
    id: "vesper_creator_badge",
    description: "Vesper Creator",
    key: "Vesper Creator",
    name: "Vesper Creator",
    detail: "Created Vesper.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: VESPER_CREATOR_BADGE_ICON,
    largeIconSrc: VESPER_CREATOR_BADGE_ICON,
    obtainedAt: "2026-10-07T12:00:00.000Z",
    component: AnimatedVesperCreatorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => VESPER_CREATOR_IDS.includes(userId),
};

function AnimatedVitraCreatorBadge() {
    return (
        <Tooltip
            text={
                <div className="deadbolt-creator-tip">
                    <div className="vitra-creator-tip-title">Vitra Creator</div>
                    <div className="deadbolt-creator-tip-sub">Crafted {VITRA_CREATED}</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className="vitra-creator-badge"
                    role="img"
                    aria-label="Vitra Creator"
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                    style={{ backgroundImage: `url("${VITRA_CREATOR_BADGE_ICON}")` }}
                />
            )}
        </Tooltip>
    );
}

const VitraCreatorBadge: ProfileBadge = {
    id: "vitra_creator_badge",
    description: "Vitra Creator",
    key: "Vitra Creator",
    name: "Vitra Creator",
    detail: "Created Vitra.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: VITRA_CREATOR_BADGE_ICON,
    largeIconSrc: VITRA_CREATOR_BADGE_ICON,
    obtainedAt: "2026-10-07T12:00:00.000Z",
    component: AnimatedVitraCreatorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => VITRA_CREATOR_IDS.includes(userId),
};

function AnimatedRuinednzBadge() {
    return (
        <Tooltip
            text={
                <div className="ruinednz-tip">
                    <div className="ruinednz-tip-title">ruinednz</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className="ruinednz-badge"
                    role="img"
                    aria-label="ruinednz"
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                >
                    <img src={RUINEDNZ_BADGE_ICON} alt="" draggable={false} />
                </span>
            )}
        </Tooltip>
    );
}

const RuinednzBadge: ProfileBadge = {
    id: "ruinednz_badge",
    description: "ruinednz",
    key: "ruinednz",
    name: "ruinednz",
    detail: "One of a kind.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: RUINEDNZ_BADGE_ICON,
    largeIconSrc: RUINEDNZ_BADGE_ICON,
    component: AnimatedRuinednzBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => RUINEDNZ_IDS.includes(userId),
};

function AnimatedDeadboltContributorBadge() {
    return (
        <Tooltip
            text={
                <div className={roleClass("deadbolt-contributor-tip", "contributor")}>
                    <div className="deadbolt-contributor-tip-title" style={roleTitleStyle("contributor")}>{DeadboltContributorBadge.name}</div>
                    {roleEdit("contributor")?.subtitle && <div className="deadbolt-creator-tip-sub">{roleEdit("contributor")?.subtitle}</div>}
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className={roleClass("deadbolt-contributor-badge", "contributor")}
                    role="img"
                    aria-label={DeadboltContributorBadge.name}
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                    style={{ cursor: "pointer" }}
                >
                    <img src={DeadboltContributorBadge.iconSrc} alt="" draggable={false} />
                </span>
            )}
        </Tooltip>
    );
}

const DeadboltContributorBadge: ProfileBadge = {
    id: "deadbolt_contributor_badge",
    description: "Deadbolt Contributor",
    key: "Deadbolt Contributor",
    name: "Deadbolt Contributor",
    detail: "Helped build Deadbolt.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.EPIC,
    iconSrc: DEADBOLT_CONTRIBUTOR_BADGE_ICON,
    largeIconSrc: DEADBOLT_CONTRIBUTOR_BADGE_ICON,
    component: AnimatedDeadboltContributorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => DEADBOLT_CONTRIBUTOR_IDS.includes(userId),
    onClick: (_, { userId }) => openContributorModal(UserStore.getUser(userId)),
};

function PluginCreatorBadgeComponent({ userId }: ProfileBadge & BadgeUserArgs) {
    const count = getDeadboltPluginsBy(userId).length;

    return (
        <Tooltip
            text={
                <div className={roleClass("deadbolt-plugin-creator-tip", "plugin_creator")}>
                    <div className="deadbolt-plugin-creator-tip-title" style={roleTitleStyle("plugin_creator")}>{PluginCreatorBadge.name}</div>
                    <div className="deadbolt-plugin-creator-tip-sub">{(roleEdit("plugin_creator")?.subtitle ?? "Made {plugins} - click to see").replaceAll("{plugins}", pluralize(count, "Deadbolt plugin"))}</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className={roleClass("deadbolt-plugin-creator-badge", "plugin_creator")}
                    role="img"
                    aria-label={PluginCreatorBadge.name}
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                    style={{ cursor: "pointer" }}
                >
                    <img src={PluginCreatorBadge.iconSrc} alt="" draggable={false} />
                </span>
            )}
        </Tooltip>
    );
}

const PluginCreatorBadge: ProfileBadge = {
    id: "deadbolt_plugin_creator_badge",
    description: "Plugin Creator",
    key: "Plugin Creator",
    name: "Plugin Creator",
    detail: "Made a plugin that ships with Deadbolt.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.EPIC,
    iconSrc: PLUGIN_CREATOR_BADGE_ICON,
    largeIconSrc: PLUGIN_CREATOR_BADGE_ICON,
    component: PluginCreatorBadgeComponent,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => !DEADBOLT_CREATOR_IDS.includes(userId) && getDeadboltPluginsBy(userId).length > 0,
    onClick: (_, { userId }) => openContributorModal(UserStore.getUser(userId)),
};

function AnimatedNullCreatorBadge() {
    const mask = `url("${NULL_CREATOR_BADGE_ICON}")`;

    return (
        <Tooltip
            text={
                <div className="null-creator-tip">
                    <div className="null-creator-tip-title">Null Creator</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className="null-creator-badge"
                    role="img"
                    aria-label="Null Creator"
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                >
                    <img src={NULL_CREATOR_BADGE_ICON} alt="" draggable={false} />
                    <span className="null-creator-sheen" style={{ WebkitMaskImage: mask, maskImage: mask }} />
                </span>
            )}
        </Tooltip>
    );
}

const NullCreatorBadge: ProfileBadge = {
    id: "null_creator_badge",
    description: "Null Creator",
    key: "Null Creator",
    name: "Null Creator",
    detail: "Created Null.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: NULL_CREATOR_BADGE_ICON,
    largeIconSrc: NULL_CREATOR_BADGE_ICON,
    component: AnimatedNullCreatorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => NULL_CREATOR_IDS.includes(userId),
};

function AnimatedAvoraCreatorBadge() {
    const mask = `url("${AVORA_CREATOR_BADGE_ICON}")`;

    return (
        <Tooltip
            text={
                <div className="avora-creator-tip">
                    <div className="avora-creator-tip-title">Avora Creator</div>
                </div>
            }
        >
            {({ onMouseEnter, onMouseLeave }) => (
                <span
                    className="avora-creator-badge"
                    role="img"
                    aria-label="Avora Creator"
                    onMouseEnter={onMouseEnter}
                    onMouseLeave={onMouseLeave}
                >
                    <img src={AVORA_CREATOR_BADGE_ICON} alt="" draggable={false} />
                    <span className="avora-creator-shine" style={{ WebkitMaskImage: mask, maskImage: mask }} />
                </span>
            )}
        </Tooltip>
    );
}

const AvoraCreatorBadge: ProfileBadge = {
    id: "avora_creator_badge",
    description: "Avora Creator",
    key: "Avora Creator",
    name: "Avora Creator",
    detail: "Created Avora.",
    infoLabel: "Deadbolt",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: AVORA_CREATOR_BADGE_ICON,
    largeIconSrc: AVORA_CREATOR_BADGE_ICON,
    component: AnimatedAvoraCreatorBadge,
    position: BadgePosition.START,
    shouldShow: ({ userId }) => AVORA_CREATOR_IDS.includes(userId),
};

const DEADBOLT_BADGES = [PluginCreatorBadge, DeadboltContributorBadge, RuinednzBadge, VitraCreatorBadge, VesperCreatorBadge, DeadboltCreatorBadge, NullCreatorBadge, AvoraCreatorBadge];

export function visibleDeadboltBadgesOf(userId: string): ProfileBadge[] {
    const args = { userId, guildId: "" };
    const visible = (b: ProfileBadge) => owns(b, args) && !isBadgeHidden(userId, b.id);
    const requested = requestedBadgesOf(userId).filter(b => !isBadgeHidden(userId, b.id));
    return [
        ...DEADBOLT_BADGES.filter(visible).reverse(),
        ...requested,
    ];
}

export { badgeChangesVersion, subscribeBadgeChanges } from "./badgeChanges";

export function deadboltBadgesOf(userId: string): ProfileBadge[] {
    const args = { userId, guildId: "" };
    return [...DEADBOLT_BADGES.filter(b => owns(b, args)).reverse(), ...requestedBadgesOf(userId)];
}

const UserPluginContributorBadge: ProfileBadge = {
    id: "user_plugin_contributor_badge",
    description: "User Plugin Contributor",
    infoLabel: "Equicord",
    rarity: BadgeRarity.MYTHIC,
    iconSrc: "https://cdn.discordapp.com/emojis/1419345679729295420.webp?size=128",
    largeIconSrc: "https://cdn.discordapp.com/emojis/1419345679729295420.webp?size=512",
    position: BadgePosition.START,
    shouldShow: ({ userId }) => {
        if (!IS_DEV) return false;
        const allPlugins = Object.values(Plugins);
        return allPlugins.some(p => {
            const pluginMeta = PluginMeta[p.name];
            return pluginMeta?.userPlugin && p.authors.some(a => a.id.toString() === userId);
        });
    },
    onClick: (_, { userId }) => openContributorModal(UserStore.getUser(userId)),
    props: {
        style: {
            borderRadius: "50%",
            transform: "scale(0.9)"
        }
    },
};

const PROFILE_BADGES = [
    ContributorBadge,
    EquicordContributorBadge,
    RequestedBadges,
    ...[PluginCreatorBadge, DeadboltContributorBadge].map(hideable),
    ...[RuinednzBadge, VitraCreatorBadge, VesperCreatorBadge, DeadboltCreatorBadge, NullCreatorBadge, AvoraCreatorBadge].map(hideable),
    UserPluginContributorBadge
];

const ROLE_DEFAULTS = ([
    ["owner", DeadboltCreatorBadge],
    ["contributor", DeadboltContributorBadge],
    ["plugin_creator", PluginCreatorBadge],
] as const).map(([key, badge]) => ({ key, id: badge.id, name: badge.name, detail: badge.detail, icon: badge.iconSrc }));

function applyRoleEdits() {
    for (const role of ROLE_DEFAULTS) {
        const edit = roleEdit(role.key);
        const name = edit?.name ?? role.name;
        const icon = edit?.image ?? role.icon;
        for (const badge of [...DEADBOLT_BADGES, ...PROFILE_BADGES]) {
            if (badge.id === role.id) Object.assign(badge, { name, description: name, detail: edit?.detail || role.detail, iconSrc: icon, largeIconSrc: icon });
        }
    }
}

interface DonorBadge {
    tooltip?: string;
    badge: string;
    "2"?: 1;
}

let DonorBadges = {} as Record<string, Array<DonorBadge>>;
let EquicordDonorBadges = {} as Record<string, Array<Record<"tooltip" | "badge", string>>>;
let DirectoryBadges = {} as Record<string, DirectoryBadge>;
let directoryState = {} as {
    badge?: DirectoryBadge;
    userId?: string;
    isViewingOtherUser?: boolean;
};

async function loadBadges(url: string, noCache = false) {
    const init = {} as RequestInit;
    if (noCache) init.cache = "no-cache";

    return await fetch(url, init).then(r => r.json());
}

async function loadAllBadges(noCache = false) {
    const vencordBadges = await loadBadges("https://badges.vencord.dev/badges.json", noCache);
    const equicordBadges = await loadBadges("https://badge.equicord.org/badges.json", noCache);

    DonorBadges = vencordBadges;
    EquicordDonorBadges = equicordBadges;
    DirectoryBadges = {};
}

const BadgeDirectoryModal = findByPropsLazy("openBadgeDirectoryModal");

export function openBadgeDirectory(badge: ProfileBadge & BadgeUserArgs, badgeId?: string | number) {
    const user = UserStore.getUser(badge.userId);
    BadgeDirectoryModal.openBadgeDirectoryModal({
        initialBadgeId: badgeId,
        targetUserId: badge.userId,
        targetUsername: user?.globalName ?? user?.username
    });
}

let intervalId: any;
let hiddenIntervalId: any;

function toDirectoryBadge(b: ProfileBadge, userId: string): DirectoryBadge {
    const id = `vc-${userId}-${b.id}`;
    const cached = DirectoryBadges[id];
    if (cached && cached.simple_icon_url === b.iconSrc && cached.name === (b.name ?? b.description ?? "")) return cached;

    return DirectoryBadges[id] = {
        badge_id: id,
        name: b.name ?? b.description ?? "",
        description: b.detail ?? b.description ?? b.name ?? "",
        info_label: b.infoLabel ?? "Equicord",
        rarity: b.rarity ?? BadgeRarity.COMMON,
        simple_icon_url: b.iconSrc!,
        complex_icon_static_url: b.largeIconSrc ?? b.iconSrc!,
        obtained_at: b.obtainedAt,
        is_earnable: false,
        owned: true,
        hidden: false,
        tiers: [],
        userId,
        originalBadgeId: b.id
    };
}

export function BadgeContextMenu({ badge }: { badge: Omit<ProfileBadge, "id"> & BadgeUserArgs; }) {
    return (
        <Menu.Menu
            navId="vc-badge-context"
            onClose={ContextMenuApi.closeContextMenu}
            contextMenuAPIArguments={[{ badge }]}
            aria-label="Badge Options"
        >
            {badge.description && (
                <Menu.MenuItem
                    id="vc-badge-copy-name"
                    label="Copy Badge Name"
                    action={() => copyWithToast(badge.description!)}
                    leadingAccessory={{ type: "icon", icon: CopyIcon }}
                />
            )}
            {badge.iconSrc && (
                <Menu.MenuItem
                    id="vc-badge-copy-link"
                    label="Copy Badge Image Link"
                    action={() => copyWithToast(badge.iconSrc!)}
                    leadingAccessory={{ type: "icon", icon: LinkIcon }}
                />
            )}
        </Menu.Menu>
    );
}

function syncBadgePause() {
    document.documentElement.classList.toggle("deadbolt-badges-paused", !document.hasFocus());
}

export default definePlugin({
    name: "BadgeAPI",
    description: "API to add badges to users",
    authors: [Devs.Megu, Devs.Ven, Devs.TheSun, Devs.kaxtusik],
    required: true,
    patches: [
        {
            find: "#{intl::PROFILE_USER_BADGES}",
            replacement: [
                {
                    match: /alt:" ","aria-hidden":!0,src:.{0,50}(\i).iconSrc/,
                    replace: "...$1.props,$&"
                },
                // Path with 2026-04-badge-discovery OFF
                {
                    match: /(?<=forceOpen:.{0,40}?ariaHidden:!0,)children:(?=.{0,50}?(\i)\.id)/,
                    replace: "children:$1.component?$self.renderBadgeComponent({...$1}):"
                },
                // Path with 2026-04-badge-discovery ON
                {
                    match: /(?<=fallbackIconSrc:.{0,50}?)children:(?=.{0,50}?(\i)\.id)/,
                    replace: "children:$1.component?$self.renderBadgeComponent({...$1}):"
                },
                // handle onClick and onContextMenu
                {
                    match: /href:(\i)\.link/,
                    replace: "...$self.getBadgeMouseEventHandlers($1),$&"
                },
                {
                    match: /legacyBadgeId:(\i),userId:(\i),.{0,100}?=\i,\i=\(0,\i\.\i\)\(\1\)/,
                    replace: "$&??$self.getDirectoryBadgeId($1,$2)"
                }
            ]
        },
        {
            find: "getLegacyUsername(){",
            replacement: {
                match: /getBadges\(\)\{.{0,100}?return\[/,
                replace: "$&...$self.getBadges(this),"
            }
        },
        {
            find: '"BadgeDirectoryStore"',
            replacement: {
                match: /getBadgeById\((\i),(\i)\)\{/,
                replace: "$&const vencordBadge=$self.getDirectoryBadge($1);if(vencordBadge)return vencordBadge;"
            }
        },
        {
            find: "badge_directory_closed",
            replacement: [
                {
                    match: /(\i\.\i\.getBadges\((\i)\))(?=:\[\],\[\2\]\))/,
                    replace: "[...$1,...$self.getDirectoryBadges($2)]"
                },
                {
                    match: /(?<=\}\),)(?=null!=(\i)&&(?:\(\i\?)?\(0,\i\.jsx\)\(\i,\{badge:\1,.{0,100}?isViewingOtherUser:(\i),.{0,100}?displayedUserId:(\i))/,
                    replace: "$self.setDirectoryBadgeState($1,$3,$2),"
                },
                {
                    match: /(?<=!\i&&\i)(?=\]\}\))/,
                    replace: ",$self.renderDirectoryBadgeContent()"
                }
            ]
        }
    ],

    // for access from the console or other plugins
    get DonorBadges() {
        return DonorBadges;
    },

    get EquicordDonorBadges() {
        return EquicordDonorBadges;
    },

    toolboxActions: {
        async "Refetch Badges"() {
            await Promise.all([loadAllBadges(true), loadRequestedBadges(), loadHiddenBadges(), loadRoleBadges(applyRoleEdits)]);
            showToast({ text: "Successfully refetched badges!", variant: "success" });
        }
    },

    userProfileBadges: PROFILE_BADGES,

    async start() {
        window.addEventListener("focus", syncBadgePause);
        window.addEventListener("blur", syncBadgePause);
        syncBadgePause();
        loadRequestedBadges();
        loadHiddenBadges();
        loadRoleBadges(applyRoleEdits);
        clearInterval(hiddenIntervalId);
        hiddenIntervalId = setInterval(() => {
            loadHiddenBadges();
            loadRequestedBadges();
            loadRoleBadges(applyRoleEdits);
        }, 1000 * 60 * 5);
        clearInterval(intervalId);
        intervalId = setInterval(() => {
            loadAllBadges();
        }, 1000 * 60 * 30); // 30 minutes
        await loadAllBadges();
    },

    async stop() {
        window.removeEventListener("focus", syncBadgePause);
        window.removeEventListener("blur", syncBadgePause);
        document.documentElement.classList.remove("deadbolt-badges-paused");
        clearInterval(intervalId);
        clearInterval(hiddenIntervalId);
        DirectoryBadges = {};
        directoryState = {};
    },

    getBadges(profile: { userId: string; guildId: string; }) {
        if (!profile) return [];

        try {
            return _getBadges(profile);
        } catch (e) {
            new Logger("BadgeAPI#getBadges").error(e);
            return [];
        }
    },

    getDirectoryBadge(id: string) {
        return DirectoryBadges[id];
    },

    getDirectoryBadges(userId: string) {
        return this.getBadges({ userId, guildId: "" })
            .filter(b => b.iconSrc)
            .map(b => toDirectoryBadge(b, userId));
    },

    getDirectoryBadgeId(badgeId: string, userId?: string) {
        if (!userId) return;

        const badge = this.getBadges({ userId, guildId: "" })
            .find(b => b.id === badgeId && b.iconSrc);

        if (badge) return toDirectoryBadge(badge, userId).badge_id;
    },

    renderBadgeComponent: ErrorBoundary.wrap((badge: ProfileBadge & BadgeUserArgs) => {
        const Component = badge.component!;
        const { onClick, onContextMenu } = badge;
        const onMenu = onContextMenu && ((e: React.MouseEvent) => onContextMenu(e, badge));
        if (onClick) {
            return (
                <span style={{ display: "contents" }} onClick={e => onClick(e, badge)} onContextMenu={onMenu}>
                    <Component {...badge} />
                </span>
            );
        }
        if (!badge.iconSrc || !badge.userId) return onMenu ? <span style={{ display: "contents" }} onContextMenu={onMenu}><Component {...badge} /></span> : <Component {...badge} />;

        const badgeId = toDirectoryBadge(badge, badge.userId).badge_id;
        return (
            <span style={{ display: "contents" }} onClick={() => openBadgeDirectory(badge, badgeId)} onContextMenu={onMenu}>
                <Component {...badge} />
            </span>
        );
    }, { noop: true }),

    setDirectoryBadgeState(badge?: DirectoryBadge, userId?: string, isViewingOtherUser?: boolean) {
        directoryState = { badge, userId, isViewingOtherUser };
        return null;
    },

    renderDirectoryBadgeContent() {
        const badgeId = typeof directoryState.badge?.badge_id === "string"
            ? directoryState.badge.badge_id
            : typeof directoryState.badge?.badge_id === "number"
                ? String(directoryState.badge.badge_id)
                : "";

        return (
            <ErrorBoundary key={badgeId} noop>
                <BadgeDirectoryDetail
                    badge={directoryState.badge}
                    userId={directoryState.userId}
                    isViewingOtherUser={directoryState.isViewingOtherUser}
                />
            </ErrorBoundary>
        );
    },

    getBadgeMouseEventHandlers(badge: ProfileBadge & BadgeUserArgs) {
        const handlers = {} as Record<string, (e: React.MouseEvent) => void>;

        if (!badge) return handlers; // sanity check

        const { onClick, onContextMenu } = badge;

        if (onClick) handlers.onClick = e => onClick(e, badge);
        if (onContextMenu) handlers.onContextMenu = e => onContextMenu(e, badge);

        return handlers;
    },

    getDonorBadges(userId: string) {
        return DonorBadges[userId]?.map((badge, idx) => {
            let largeIconSrc: string | undefined = undefined;
            if (badge["2"]) {
                const url = new URL(badge.badge);
                url.pathname = url.pathname.replace(/(\.[^/.]+)$/, "@2x$1");
                largeIconSrc = url.toString();
            }

            return {
                id: `vencord_donor_badge_${idx}`,
                iconSrc: badge.badge,
                largeIconSrc,
                description: badge.tooltip,
                name: badge.tooltip,
                infoLabel: "Vencord Donor",
                rarity: BadgeRarity.MYTHIC,
                position: BadgePosition.START,
                props: {
                    style: {
                        borderRadius: "50%",
                        transform: "scale(0.9)" // The image is a bit too big compared to default badges
                    }
                },
                onContextMenu(event, badge) {
                    ContextMenuApi.openContextMenu(event, () => <BadgeContextMenu badge={badge} />);
                },
                onClick() {
                    return VencordDonorModal();
                },
            } satisfies ProfileBadge;
        });
    },

    getEquicordDonorBadges(userId: string) {
        return EquicordDonorBadges[userId]?.map((badge, idx) => ({
            id: `equicord_donor_badge_${idx}`,
            iconSrc: badge.badge,
            description: badge.tooltip,
            name: badge.tooltip,
            infoLabel: badge.tooltip === "Equicord Translator" ? "Equicord" : "Equicord Donor",
            rarity: BadgeRarity.MYTHIC,
            position: BadgePosition.START,
            props: {
                style: {
                    borderRadius: "50%",
                    transform: "scale(0.9)" // The image is a bit too big compared to default badges
                }
            },
            onContextMenu(event, badge) {
                ContextMenuApi.openContextMenu(event, () => <BadgeContextMenu badge={badge} />);
            },
            onClick() {
                return badge.tooltip === "Equicord Translator" ? EquicordTranslatorModal() : EquicordDonorModal();
            },
        } satisfies ProfileBadge));
    }
});
