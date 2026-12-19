/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./styles.css";

import { definePluginSettings } from "@api/Settings";
import BadgeAPI, { badgeChangesVersion, openBadgeDirectory, subscribeBadgeChanges, visibleDeadboltBadgesOf } from "@plugins/_api/badges";
import { Devs } from "@utils/constants";
import definePlugin, { makeRange, OptionType } from "@utils/types";
import { findComponentByCodeLazy, findCssClassesLazy } from "@webpack";
import { Clickable, React } from "@webpack/common";

const { roleIcon } = findCssClassesLazy("roleIcon", "separator");
const RoleIconComponent = findComponentByCodeLazy("#{intl::ROLE_ICON_ALT_TEXT}");

const settings = definePluginSettings({
    badgeSize: {
        type: OptionType.SLIDER,
        description: "How big each badge is, in pixels.",
        markers: makeRange(16, 26),
        default: 20
    },
    maxBadges: {
        type: OptionType.NUMBER,
        description: "Most badges shown next to a name. The rest go into a +N chip that opens the full badge list.",
        default: 12,
        isValid: (value: number) => Number.isInteger(value) && value >= 1 || "Show at least one badge."
    }
});

const SETTING_KEYS: ("badgeSize" | "maxBadges")[] = ["badgeSize", "maxBadges"];

type Badge = ReturnType<typeof visibleDeadboltBadgesOf>[number];

const cache = new Map<string, Badge[]>();
const CACHE_LIMIT = 500;
const NONE: Badge[] = [];
let cachedVersion = -1;

function badgesFor(userId: string) {
    const version = badgeChangesVersion();
    if (version !== cachedVersion) {
        cache.clear();
        cachedVersion = version;
    }
    let list = cache.get(userId);
    if (!list) {
        const found = visibleDeadboltBadgesOf(userId).filter(b => b.component || b.iconSrc);
        list = found.length ? found : NONE;
        if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value!);
        cache.set(userId, list);
    }
    return list;
}

const listeners = new Set<() => void>();
let unsubscribe: (() => void) | undefined;

function subscribe(listener: () => void) {
    listeners.add(listener);
    if (!unsubscribe) unsubscribe = subscribeBadgeChanges(() => listeners.forEach(l => l()));
    return () => {
        listeners.delete(listener);
        if (!listeners.size) {
            unsubscribe?.();
            unsubscribe = undefined;
        }
    };
}

let observer: IntersectionObserver | undefined;

function getObserver() {
    return observer ??= new IntersectionObserver(entries => {
        for (const entry of entries) entry.target.classList.toggle("vc-live", entry.isIntersecting);
    });
}

function RowImpl({ userId, badges, badgeSize, maxBadges }: { userId: string; badges: Badge[]; badgeSize: number; maxBadges: number; }) {
    const RenderBadge = BadgeAPI.renderBadgeComponent;
    const ref = React.useRef<HTMLSpanElement>(null);
    React.useEffect(() => {
        const el = ref.current;
        if (!el) return;
        const io = getObserver();
        io.observe(el);
        return () => io.unobserve(el);
    }, []);
    const shown = badges.length > maxBadges ? badges.slice(0, maxBadges - 1) : badges;
    const rest = badges.slice(shown.length);

    const openRest = () => openBadgeDirectory(
        { ...rest[0], userId, guildId: "" },
        BadgeAPI.getDirectoryBadgeId(rest[0].id ?? "", userId)
    );

    return (
        <span ref={ref} className="vc-deadbolt-chat-badges" style={{ "--vc-deadbolt-chat-badge-size": `${badgeSize}px` } as React.CSSProperties}>
            {shown.map(badge => badge.component
                ? (
                    <span key={badge.id} className="vc-deadbolt-chat-badge" style={{ zoom: badgeSize / 22 }}>
                        <RenderBadge {...badge} userId={userId} guildId="" />
                    </span>
                )
                : (
                    <RoleIconComponent
                        key={badge.id}
                        className={roleIcon}
                        name={badge.name ?? badge.description}
                        size={badgeSize}
                        src={badge.iconSrc}
                    />
                ))}
            {rest.length > 0 && (
                <Clickable className="vc-deadbolt-chat-badges-more" aria-label={`${rest.length} more badges`} onClick={openRest}>
                    +{rest.length}
                </Clickable>
            )}
        </span>
    );
}

let MemoRow: typeof RowImpl | undefined;

function DeadboltChatBadges({ userId }: { userId: string; }) {
    React.useSyncExternalStore(subscribe, badgeChangesVersion);
    const { badgeSize, maxBadges } = settings.use(SETTING_KEYS);
    const badges = badgesFor(userId);
    if (!badges.length) return null;
    MemoRow ??= React.memo(RowImpl) as typeof RowImpl;
    return <MemoRow userId={userId} badges={badges} badgeSize={badgeSize} maxBadges={maxBadges} />;
}

export default definePlugin({
    name: "DeadboltBadgesInChat",
    description: "Shows people's Deadbolt badges next to their name in chat.",
    authors: [Devs.K3],
    tags: ["Appearance", "Chat"],
    dependencies: ["MessageDecorationsAPI"],
    enabledByDefault: true,
    settings,
    stop() {
        cache.clear();
        cachedVersion = -1;
        observer?.disconnect();
        observer = undefined;
    },
    renderMessageDecoration(props) {
        const author = props.message?.author;
        return author ? <DeadboltChatBadges userId={author.id} /> : null;
    }
});
