/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings, Settings } from "@api/Settings";
import { Button } from "@components/Button";
import ErrorBoundary from "@components/ErrorBoundary";
import { Heading } from "@components/Heading";
import { PinIcon } from "@components/Icons";
import { Margins } from "@components/margins";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { classes } from "@utils/misc";
import { useForceUpdater } from "@utils/react";
import definePlugin, { OptionType, StartAt } from "@utils/types";
import { chooseFile } from "@utils/web";
import { Channel, RenderModalProps } from "@vencord/discord-types";
import { findComponentByCodeLazy, findCssClassesLazy } from "@webpack";
import { ChannelStore, Clickable, ColorPicker, ContextMenuApi, FluxDispatcher, FriendRowStore, loadUserSettingsModal, Menu, Modal, openModalLazy, PrivateChannelSortStore, React, RelationshipStore, SelectedChannelStore, TextInput, useMemo, UserStore, useState, useStateFromStores } from "@webpack/common";

const DEFAULT_CHUNK_SIZE = 256;
const DEFAULT_COLOR = 10070709;

const SWATCHES = [
    1752220,
    3066993,
    3447003,
    10181046,
    15277667,
    15844367,
    15105570,
    15158332,
    9807270,
    6323595,

    1146986,
    2067276,
    2123412,
    7419530,
    11342935,
    12745742,
    11027200,
    10038562,
    9936031,
    5533306
];


const enum PinOrder {
    LastMessage,
    Custom
}

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom }
        ],
        onChange: () => FluxDispatcher.dispatch({ type: "FRIENDS_LIST_TEAR_DOWN" })
    },
    canCollapseDmSection: {
        type: OptionType.BOOLEAN,
        displayName: "Can Collapse DM Section",
        description: "Allow uncategorised DMs section to be collapsable",
        default: false
    },
    dmSectionCollapsed: {
        type: OptionType.BOOLEAN,
        displayName: "DM Section Collapsed",
        description: "Collapse DM section",
        default: false,
        hidden: true
    },
    friendsSidebarGroupDms: {
        type: OptionType.BOOLEAN,
        description: "Show pinned group DMs in the friends sidebar.",
        default: true,
        onChange: () => FluxDispatcher.dispatch({ type: "FRIENDS_LIST_TEAR_DOWN" })
    },
    userBasedCategoryList: {
        type: OptionType.CUSTOM,
        default: {} as Record<string, Category[]>,
        description: "",
        onChange: () => FluxDispatcher.dispatch({ type: "FRIENDS_LIST_TEAR_DOWN" })
    },
});


interface Category {
    id: string;
    name: string;
    color: number;
    channels: string[];
    collapsed?: boolean;
    /** An emoji, or a small image stored as a data URL */
    icon?: string;
}

let forceUpdateDms: (() => void) | undefined = undefined;
let lastPrivateChannelIds: string[] | null = null;
const lastSortOrder = new Map<string, number>();
let currentUserCategories: Category[] = [];

async function init() {
    const userId = UserStore.getCurrentUser()?.id;
    if (userId == null) return;

    // First run: bring over the categories made with the built-in PinDMs
    if (!(userId in settings.store.userBasedCategoryList)) {
        const old = Settings.plugins.PinDMs?.userBasedCategoryList?.[userId];
        settings.store.userBasedCategoryList[userId] = old ? JSON.parse(JSON.stringify(old)) : [];
    }

    currentUserCategories = settings.store.userBasedCategoryList[userId];
    forceUpdateDms?.();
}

function usePinnedDms() {
    forceUpdateDms = useForceUpdater();
    settings.use(["pinOrder", "canCollapseDmSection", "dmSectionCollapsed", "userBasedCategoryList"]);
}

function getCategory(id: string) {
    return currentUserCategories.find(c => c.id === id);
}

function getCategoryByIndex(index: number) {
    return currentUserCategories[index];
}

function createCategory(category: Category) {
    currentUserCategories.push(category);
}

function addChannelToCategory(channelId: string, categoryId: string) {
    const category = currentUserCategories.find(c => c.id === categoryId);
    if (category == null) return;

    if (category.channels.includes(channelId)) return;

    category.channels.push(channelId);
}

function removeChannelFromCategory(channelId: string) {
    const category = currentUserCategories.find(c => c.channels.includes(channelId));
    if (category == null) return;

    category.channels = category.channels.filter(c => c !== channelId);
}

function removeCategory(categoryId: string) {
    const categoryIndex = currentUserCategories.findIndex(c => c.id === categoryId);
    if (categoryIndex === -1) return;

    currentUserCategories.splice(categoryIndex, 1);
}

function collapseCategory(id: string, value = true) {
    const category = currentUserCategories.find(c => c.id === id);
    if (category == null) return;

    category.collapsed = value;
}

// Utils
function isPinned(id: string) {
    return currentUserCategories.some(c => c.channels.includes(id));
}

function categoryLen() {
    return currentUserCategories.length;
}

function getSections() {
    return currentUserCategories.reduce((acc, category) => {
        acc.push(category.channels.length === 0 ? 1 : category.channels.length);
        return acc;
    }, [] as number[]);
}

function getSortOrder(ids: string[]) {
    if (ids !== lastPrivateChannelIds) {
        lastPrivateChannelIds = ids;
        lastSortOrder.clear();
        for (let i = 0; i < ids.length; i++) {
            lastSortOrder.set(ids[i], i);
        }
    }
    return lastSortOrder;
}

function getCategoryChannels(category: Category): string[] {
    if (category.channels.length === 0) return [];

    if (settings.store.pinOrder === PinOrder.LastMessage) {
        const sortedChannels = PrivateChannelSortStore.getPrivateChannelIds();
        const order = getSortOrder(sortedChannels);
        return [...category.channels].sort((a, b) => {
            return (order.get(a) ?? Infinity) - (order.get(b) ?? Infinity);
        });
    }

    return category.channels;
}

function getAllUncollapsedChannels() {
    return currentUserCategories
        .filter(c => !c.collapsed)
        .flatMap(getCategoryChannels);
}

// Move categories
const canMoveArrayInDirection = (array: any[], index: number, direction: -1 | 1) => {
    const a = array[index];
    const b = array[index + direction];

    return a && b;
};

const canMoveCategoryInDirection = (id: string, direction: -1 | 1) => {
    const categoryIndex = currentUserCategories.findIndex(m => m.id === id);
    return canMoveArrayInDirection(currentUserCategories, categoryIndex, direction);
};

const canMoveCategory = (id: string) => canMoveCategoryInDirection(id, -1) || canMoveCategoryInDirection(id, 1);

const canMoveChannelInDirection = (channelId: string, direction: -1 | 1) => {
    const category = currentUserCategories.find(c => c.channels.includes(channelId));
    if (category == null) return false;

    const channelIndex = category.channels.indexOf(channelId);
    return canMoveArrayInDirection(category.channels, channelIndex, direction);
};

function swapElementsInArray(array: any[], index1: number, index2: number) {
    if (!array[index1] || !array[index2]) return;
    [array[index1], array[index2]] = [array[index2], array[index1]];
}

function moveCategory(id: string, direction: -1 | 1) {
    const a = currentUserCategories.findIndex(m => m.id === id);
    const b = a + direction;

    swapElementsInArray(currentUserCategories, a, b);
}

function moveChannel(channelId: string, direction: -1 | 1) {
    const category = currentUserCategories.find(c => c.channels.includes(channelId));
    if (category == null) return;

    const a = category.channels.indexOf(channelId);
    const b = a + direction;

    swapElementsInArray(category.channels, a, b);
}

// Drag and drop
type Dragged = { type: "category" | "dm"; id: string; };
let dragged: Dragged | null = null;

function moveItem<T>(list: T[], from: number, to: number) {
    const [item] = list.splice(from, 1);
    list.splice(from < to ? to - 1 : to, 0, item);
}

function dropCategory(id: string, targetId: string, after: boolean) {
    const from = currentUserCategories.findIndex(c => c.id === id);
    const to = currentUserCategories.findIndex(c => c.id === targetId);
    if (from === -1 || to === -1 || from === to) return;

    moveItem(currentUserCategories, from, to + Number(after));
}

function dropChannel(channelId: string, categoryId: string, targetId?: string, after = false) {
    if (channelId === targetId || !getCategory(categoryId)) return;

    // Dropping at a position only makes sense with a custom order, so keep what is on screen and switch to it
    if (targetId && settings.store.pinOrder === PinOrder.LastMessage) {
        for (const category of currentUserCategories) category.channels = [...getCategoryChannels(category)];
        settings.store.pinOrder = PinOrder.Custom;
    }

    for (const category of currentUserCategories) {
        if (category.channels.includes(channelId)) category.channels = category.channels.filter(c => c !== channelId);
    }

    const category = getCategory(categoryId)!;
    const channels = [...category.channels];
    const index = targetId ? channels.indexOf(targetId) + Number(after) : channels.length;
    channels.splice(index, 0, channelId);
    category.channels = channels;
}

// DM links dragged from the unpinned list carry their URL
function draggedItem(e: React.DragEvent): Dragged | null {
    if (dragged) return dragged;
    const id = e.dataTransfer.getData("text/uri-list").match(/\/channels\/@me\/(\d+)/)?.[1];
    return id ? { type: "dm", id } : null;
}

function clearIndicator(element: Element) {
    element.classList.remove("vc-pindmsplus-before", "vc-pindmsplus-after", "vc-pindmsplus-into");
}

function dragProps(self: Dragged, onDrop: (item: Dragged, after: boolean) => void) {
    const isAfter = (e: React.DragEvent) => {
        const { top, height } = e.currentTarget.getBoundingClientRect();
        return e.clientY > top + height / 2;
    };

    return {
        draggable: true,
        onDragStart(e: React.DragEvent) {
            dragged = self;
            e.dataTransfer.effectAllowed = "copyMove";
            e.dataTransfer.setData("text/plain", self.id);
        },
        onDragEnd() {
            dragged = null;
        },
        onDragOver(e: React.DragEvent) {
            // a category can only land next to another category
            if (dragged?.type === "category" && self.type === "dm") return;
            if (!dragged && !e.dataTransfer.types.includes("text/uri-list")) return;

            e.preventDefault();
            clearIndicator(e.currentTarget);
            const into = self.type === "category" && dragged?.type !== "category";
            e.currentTarget.classList.add(`vc-pindmsplus-${into ? "into" : isAfter(e) ? "after" : "before"}`);
        },
        onDragLeave(e: React.DragEvent) {
            clearIndicator(e.currentTarget);
        },
        onDrop(e: React.DragEvent) {
            e.preventDefault();
            e.stopPropagation();
            clearIndicator(e.currentTarget);
            const item = draggedItem(e);
            dragged = null;
            if (item) onDrop(item, isAfter(e));
        }
    };
}

function CategoryIcon({ icon }: { icon?: string; }) {
    if (!icon) return null;
    return icon.startsWith("data:image/")
        ? <img className="vc-pindmsplus-icon" src={icon} alt="" draggable={false} />
        : <span className="vc-pindmsplus-icon">{icon}</span>;
}

// Shrinks an uploaded image so it stays small in the settings file
async function pickIcon() {
    const file = await chooseFile("image/*");
    if (!file) return;

    const bitmap = await createImageBitmap(file);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 32;
    const scale = Math.min(32 / bitmap.width, 32 / bitmap.height);
    const width = bitmap.width * scale;
    const height = bitmap.height * scale;
    canvas.getContext("2d")!.drawImage(bitmap, (32 - width) / 2, (32 - height) / 2, width, height);
    return canvas.toDataURL("image/png");
}

interface ChannelComponentProps {
    children: React.ReactNode,
    channel: Channel,
    selected: boolean;
}

interface FriendSection {
    key: string;
    pinDms?: boolean;
    collapsed?: boolean;
    rows: { userId?: string; pinDmsChannelId?: string; }[];
}

const headerClasses = findCssClassesLazy("privateChannelsHeaderContainer", "headerText");
const PrivateChannelRow = findComponentByCodeLazy<{ channel: Channel; selected: boolean; }>(".getAnyStreamForUser(", "recipients.some(");

let lastFriendSections: { sections: FriendSection[]; order: string[] | false; result: FriendSection[]; } | null = null;

const FriendSidebarChannel = ErrorBoundary.wrap(({ channelId }: { channelId: string; }) => {
    const channel = useStateFromStores([ChannelStore], () => ChannelStore.getChannel(channelId));
    const selected = useStateFromStores([SelectedChannelStore], () => SelectedChannelStore.getChannelId() === channelId);

    return channel ? <div className="vc-pindms-sidebar-channel"><PrivateChannelRow channel={channel} selected={selected} /></div> : null;
}, { noop: true });

function openCategoryMenu(e: React.MouseEvent, category: Category) {
    ContextMenuApi.openContextMenu(e, () => (
        <Menu.Menu
            navId="vc-pindms-header-menu"
            onClose={() => FluxDispatcher.dispatch({ type: "CONTEXT_MENU_CLOSE" })}
            color="danger"
            aria-label="Pin DMs Category Menu"
        >
            <Menu.MenuItem
                id="vc-pindms-new-category"
                label="New Category"
                action={() => openCategoryModal(null, null)}
            />
            <Menu.MenuItem
                id="vc-pindms-edit-category"
                label="Edit Category"
                action={() => openCategoryModal(category.id, null)}
            />

            {
                canMoveCategory(category.id) && (
                    <>
                        {
                            canMoveCategoryInDirection(category.id, -1) && <Menu.MenuItem
                                id="vc-pindms-move-category-up"
                                label="Move Up"
                                action={() => moveCategory(category.id, -1)}
                            />
                        }
                        {
                            canMoveCategoryInDirection(category.id, 1) && <Menu.MenuItem
                                id="vc-pindms-move-category-down"
                                label="Move Down"
                                action={() => moveCategory(category.id, 1)}
                            />
                        }
                    </>

                )
            }

            <Menu.MenuSeparator />
            <Menu.MenuItem
                id="vc-pindms-delete-category"
                color="danger"
                label="Delete Category"
                action={() => removeCategory(category.id)}
            />

        </Menu.Menu>
    ));
}


interface ColorPickerWithSwatchesProps {
    className?: string;
    defaultColor: number;
    colors: number[];
    value: number;
    disabled?: boolean;
    onChange(value: number | null): void;
    renderDefaultButton?: () => React.ReactNode;
    renderCustomButton?: () => React.ReactNode;
}

const ColorPickerWithSwatches = findComponentByCodeLazy<ColorPickerWithSwatchesProps>('id:"color-picker"');

const cl = classNameFactory("vc-pindms-modal-");

interface Props {
    categoryId: string | null;
    initialChannelId: string | null;
    modalProps: RenderModalProps;
}

function useCategory(categoryId: string | null, initalChannelId: string | null) {
    const category = useMemo(() => {
        if (categoryId) {
            return getCategory(categoryId);
        } else {
            return {
                id: crypto.randomUUID(),
                name: `Pin Category ${categoryLen() + 1}`,
                color: DEFAULT_COLOR,
                collapsed: false,
                channels: initalChannelId ? [initalChannelId] : []
            };
        }
    }, [categoryId, initalChannelId]);

    return category;
}

function NewCategoryModal({ categoryId, modalProps, initialChannelId }: Props) {
    const category = useCategory(categoryId, initialChannelId);
    if (!category) return null;

    const [name, setName] = useState(category.name);
    const [color, setColor] = useState(category.color);
    const [hex, setHex] = useState("");
    const [icon, setIcon] = useState(category.icon ?? "");

    const onSave = () => {
        category.name = name;
        category.color = color;
        category.icon = icon || undefined;

        if (!categoryId) {
            createCategory(category);
        }

        modalProps.onClose();
    };

    return (
        <Modal
            {...modalProps}
            title={`${categoryId ? "Edit" : "New"} Category`}
            actions={[{
                text: categoryId ? "Save" : "Create",
                variant: "primary",
                onClick: onSave,
                disabled: !name
            }]}
        >
            <form
                className={cl("content")}
                onSubmit={e => {
                    e.preventDefault();
                    onSave();
                }}
            >
                <section>
                    <Heading className={Margins.bottom8}>Name</Heading>
                    <TextInput
                        value={name}
                        onChange={e => setName(e)}
                    />
                </section>
                <section>
                    <Heading className={Margins.bottom8}>Color</Heading>
                    <ColorPickerWithSwatches
                        className={cl("color-picker")}
                        key={category.id}
                        defaultColor={DEFAULT_COLOR}
                        colors={SWATCHES}
                        onChange={c => { setColor(c!); setHex(""); }}
                        value={color}
                        renderDefaultButton={() => null}
                        renderCustomButton={() => (
                            <ColorPicker
                                color={color}
                                onChange={c => setColor(c!)}
                                key={category.id}
                                showEyeDropper={false}
                            />
                        )}
                    />
                    <TextInput
                        value={hex}
                        placeholder={`#${color.toString(16).padStart(6, "0")}`}
                        onChange={value => {
                            setHex(value);
                            const match = value.trim().match(/^#?([\da-f]{6})$/i);
                            if (match) setColor(parseInt(match[1], 16));
                        }}
                    />
                </section>
                <section>
                    <Heading className={Margins.bottom8}>Icon</Heading>
                    <TextInput
                        value={icon.startsWith("data:") ? "" : icon}
                        placeholder={icon.startsWith("data:") ? "Using an uploaded image" : "Type or paste an emoji"}
                        maxLength={8}
                        onChange={setIcon}
                    />
                    <div className="vc-pindmsplus-icon-row">
                        <CategoryIcon icon={icon} />
                        <Button type="button" size="small" onClick={async () => setIcon(await pickIcon() ?? icon)}>Upload image</Button>
                        {icon && <Button type="button" size="small" variant="secondary" onClick={() => setIcon("")}>Remove icon</Button>}
                    </div>
                </section>
            </form>
        </Modal>
    );
}

const openCategoryModal = (categoryId: string | null, channelId: string | null) =>
    openModalLazy(async () => {
        await loadUserSettingsModal();
        return modalProps => <NewCategoryModal categoryId={categoryId} modalProps={modalProps} initialChannelId={channelId} />;
    });

function createPinMenuItem(channelId: string) {
    const pinned = isPinned(channelId);

    const showSeparator = pinned || currentUserCategories.length > 0;

    return (
        <Menu.MenuItem
            id="vc-pin-dm"
            label="Pin DMs"
        >

            {!pinned && (
                <>
                    <Menu.MenuItem
                        id="vc-add-category"
                        label="Add Category"
                        color="brand"
                        action={() => openCategoryModal(null, channelId)}
                    />
                    {showSeparator && <Menu.MenuSeparator />}

                    {
                        currentUserCategories.map(category => (
                            <Menu.MenuItem
                                key={category.id}
                                id={`pin-category-${category.id}`}
                                label={category.name}
                                action={() => addChannelToCategory(channelId, category.id)}
                            />
                        ))
                    }
                </>
            )}

            {pinned && (
                <>
                    <Menu.MenuItem
                        id="vc-unpin-dm"
                        label="Unpin DM"
                        color="danger"
                        action={() => removeChannelFromCategory(channelId)}
                    />

                    {
                        settings.store.pinOrder === PinOrder.Custom && canMoveChannelInDirection(channelId, -1) && (
                            <Menu.MenuItem
                                id="move-up"
                                label="Move Up"
                                action={() => moveChannel(channelId, -1)}
                            />
                        )
                    }

                    {
                        settings.store.pinOrder === PinOrder.Custom && canMoveChannelInDirection(channelId, 1) && (
                            <Menu.MenuItem
                                id="move-down"
                                label="Move Down"
                                action={() => moveChannel(channelId, 1)}
                            />
                        )
                    }
                </>
            )}

        </Menu.MenuItem>
    );
}

const GroupDMContext: NavContextMenuPatchCallback = (children, props) => {
    const container = findGroupChildrenByChildId("leave-channel", children);
    container?.unshift(createPinMenuItem(props.channel.id));
};

const UserContext: NavContextMenuPatchCallback = (children, props) => {
    const container = findGroupChildrenByChildId("close-dm", children);
    if (container) {
        const idx = container.findIndex(c => c?.props?.id === "close-dm");
        container.splice(idx, 0, createPinMenuItem(props.channel.id));
        return;
    }

    const channelId = ChannelStore.getDMFromUserId(props.user.id);
    const group = findGroupChildrenByChildId("message-user", children);
    if (channelId && group) {
        const idx = group.findIndex(c => c?.props?.id === "message-user");
        group.splice(idx + 1, 0, createPinMenuItem(channelId));
    }
};

const contextMenus = {
    "gdm-context": GroupDMContext,
    "user-context": UserContext
};

export default definePlugin({
    name: "PinDMsPlus",
    description: "Pin DMs into draggable categories with custom colours and icons. Replaces PinDMs, so keep that one disabled.",
    tags: ["Friends", "Organisation"],
    authors: [{ name: "K3", id: 0n }, Devs.Ven, Devs.Aria],
    settings,
    contextMenus,

    patches: [
        {
            find: '"dm-quick-launcher"===',
            replacement: [
                {
                    // Filter out pinned channels from the private channel list
                    match: /(?<=channels:\i,)privateChannelIds:(\i)(?=,listRef:)/,
                    replace: "privateChannelIds:$1.filter(c=>!$self.isPinned(c))"
                },
                {
                    // Insert the pinned channels to sections
                    match: /(?<=renderRow:this\.renderRow,)sections:\[.+?1\)]/,
                    replace: "...$self.makeProps(this,{$&})"
                },

                // Rendering
                {
                    match: /renderRow(?:",|=)(\i)=>{(?<=renderDM(?:",|=).+?(\i\.\i),\{channel:.+?)/,
                    replace: "$&if($self.isChannelIndex($1.section, $1.row))return $self.renderChannel($1.section,$1.row,$2)();"
                },
                {
                    match: /renderSection(?:",|=)(\i)=>{/,
                    replace: "$&if($self.isCategoryIndex($1.section))return $self.renderCategory($1);"
                },
                {
                    match: /renderSection(?:",|=).{0,300}?"span",{/,
                    replace: "$&...$self.makeSpanProps(),"
                },

                // Fix Row Height
                {
                    match: /(\.startsWith\("section-divider"\).+?return 1===)(\i)/,
                    replace: "$1($2-$self.categoryLen())"
                },
                {
                    match: /getRowHeight(?:",|=)\((\i),(\i)\)=>{/,
                    replace: "$&if($self.isChannelHidden($1,$2))return 0;"
                },

                // Fix ScrollTo
                {
                    // Override scrollToChannel to properly account for pinned channels
                    match: /(?<=scrollTo\(\{to:\i\}\):\(\i\+=)(\d+)\*\(.+?(?=,)/,
                    replace: "$self.getScrollOffset(arguments[0],$1,this?.props?.padding,this?.state?.preRenderedChildren,$&)"
                },
                {
                    match: /(scrollToChannel\(\i\){.{1,300})(this\.props\.privateChannelIds)/,
                    replace: "$1[...$2,...$self.getAllUncollapsedChannels()]"
                },

            ]
        },

        // forceUpdate moment
        // https://regex101.com/r/kDN9fO/1
        {
            find: ".FRIENDS},\"friends\"",
            replacement: {
                match: /let{showLibrary:\i,/,
                replace: "$self.usePinnedDms();$&"
            }
        },

        // Fix Alt Up/Down navigation
        {
            find: ".APPLICATION_STORE&&",
            replacement: {
                // channelIds = __OVERLAY__ ? stuff : [...getStaticPaths(),...channelIds)]
                match: /(?<=\i=__OVERLAY__\?\i:\[\.\.\.\i\(\),\.\.\.)\i/,
                // ....concat(pins).concat(toArray(channelIds).filter(c => !isPinned(c)))
                replace: "$self.getAllUncollapsedChannels().concat($&.filter(c=>!$self.isPinned(c)))"
            }
        },

        // fix alt+shift+up/down
        {
            find: "=()=>!1,ensureChatIsVisible:",
            replacement: {
                match: /(?<=\i===\i\.ME\?)\i\.\i\.getPrivateChannelIds\(\)/,
                replace: "$self.getAllUncollapsedChannels().concat($&.filter(c=>!$self.isPinned(c)))"
            }
        },

        // Friends sidebar
        {
            find: 'displayName="FriendRowStore"',
            replacement: [
                {
                    match: /(?<=getSections\(\)\{.{0,80}?,)\i(?=\})/,
                    replace: "$self.getFriendSections($&)"
                },
                {
                    // Track pinned DM recipients even if they aren't friends
                    match: /\i\.\i\.isFriend(?=\()/g,
                    replace: "$self.isFriendRow"
                },
                {
                    match: /\i\.\i\.getFriendIDs\(\)/g,
                    replace: "$self.getFriendRowIds($&)"
                }
            ]
        },
        {
            find: 'location:"FriendsSidebar"',
            replacement: [
                {
                    match: /(?<=\[)\i\.\i(?=\],\(\)=>\i\.\i\.getSections\(\))/g,
                    replace: "$&,$self.PrivateChannelSortStore"
                },
                {
                    match: /let (\i)=(\i\[\i\])\?\.key;return null!=\1&&(\i)\.has\(\1\)/,
                    replace: "return $self.isFriendSectionCollapsed($2,$3)"
                },
                {
                    match: /(?<=useCallback\((\i)=>\{)(?=\i\(\i=>\{let \i=new Set\(\i\);return \i\.delete\(\1\))/,
                    replace: "if($self.toggleFriendSection($1))return;"
                },
                {
                    match: /(?<=null==(\i)\|\|null==\i\?null:)(?=\i\.type===\i\.\i\.VOICE_GROUP\?)/,
                    replace: "null!=$1.pinDmsChannelId?$self.renderFriendSidebarChannel($1):"
                },
                {
                    match: /(?<=\i=(\i)\.key,\i=\i\.useCallback\(\(\)=>\i\(\i\).{0,800}?"aria-label":\i,onClick:\i,)/,
                    replace: "onContextMenu:e=>$self.openFriendSectionMenu(e,$1),"
                },
                {
                    match: /(?<=\{let\{section:(\i)\}=\i;)(?=switch\(\i\.type\))/,
                    replace: "if($1.pinDms)return $self.renderFriendSectionIcon($1);"
                },
                {
                    match: /(?<=\{let\{section:(\i)\}=\i;)(?=return \i\.type===\i\.\i\.GAME\?)/,
                    replace: "if($1.pinDms)return $self.renderFriendSectionLabel($1);"
                }
            ]
        },
    ],

    sections: null as number[] | null,

    set _instance(i: any) {
        this.instance = i;
    },

    startAt: StartAt.WebpackReady,
    start: init,
    flux: {
        CONNECTION_OPEN: init,
    },

    usePinnedDms,
    isPinned,
    categoryLen,
    getSections,
    getAllUncollapsedChannels,

    makeProps(instance, { sections }: { sections: number[]; }) {
        this._instance = instance;
        this.sections = sections;

        this.sections.splice(1, 0, ...this.getSections());

        if (this.instance?.props?.privateChannelIds?.length === 0) {
            // dont render direct messages header
            this.sections[this.sections.length - 1] = 0;
        }

        return {
            sections: this.sections,
            chunkSize: this.getChunkSize(),
        };
    },

    makeSpanProps() {
        return settings.store.canCollapseDmSection ? {
            onClick: () => this.collapseDMList(),
            role: "button",
            style: { cursor: "pointer" }
        } : undefined;
    },

    getChunkSize() {
        // the chunk size is the amount of rows (measured in pixels) that are rendered at once (probably)
        // the higher the chunk size, the more rows are rendered at once
        // also if the chunk size is 0 it will render everything at once

        const sections = this.getSections();
        const sectionHeaderSizePx = sections.length * 40;
        // (header heights + DM heights + DEFAULT_CHUNK_SIZE) * 1.5
        // we multiply everything by 1.5 so it only gets unmounted after the entire list is off screen
        return (sectionHeaderSizePx + sections.reduce((acc, v) => acc += v * 44, 0) + DEFAULT_CHUNK_SIZE) * 1.5;
    },

    isCategoryIndex(sectionIndex: number) {
        return this.sections && sectionIndex > 0 && sectionIndex < this.sections.length - 1;
    },

    isChannelIndex(sectionIndex: number, channelIndex: number) {
        if (settings.store.canCollapseDmSection && settings.store.dmSectionCollapsed && sectionIndex !== 0) {
            return true;
        }

        const category = getCategoryByIndex(sectionIndex - 1);
        return this.isCategoryIndex(sectionIndex) && (category?.channels?.length === 0 || category?.channels[channelIndex]);
    },

    collapseDMList() {
        settings.store.dmSectionCollapsed = !settings.store.dmSectionCollapsed;
    },

    isChannelHidden(categoryIndex: number, channelIndex: number) {
        if (categoryIndex === 0) return false;

        if (settings.store.canCollapseDmSection && settings.store.dmSectionCollapsed && this.getSections().length + 1 === categoryIndex)
            return true;

        if (!this.instance || !this.isChannelIndex(categoryIndex, channelIndex)) return false;

        const category = getCategoryByIndex(categoryIndex - 1);
        if (!category) return false;

        return category.collapsed && this.instance.props.selectedChannelId !== getCategoryChannels(category)[channelIndex];
    },

    getScrollOffset(channelId: string, rowHeight: number, padding: number, preRenderedChildren: number, originalOffset: number) {
        const channels = this.getAllUncollapsedChannels();

        if (!isPinned(channelId))
            return (
                (rowHeight + padding) * 2 // header
                + rowHeight * channels.length // pins
                + originalOffset // original pin offset minus pins
            );

        return rowHeight * (channels.indexOf(channelId) + preRenderedChildren) + padding;
    },

    get PrivateChannelSortStore() {
        return PrivateChannelSortStore;
    },

    isFriendRow(userId: string) {
        const channelId = ChannelStore.getDMFromUserId(userId);
        return RelationshipStore.isFriend(userId) || channelId != null && isPinned(channelId);
    },

    getFriendRowIds(friendIds: string[]) {
        return [...friendIds, ...currentUserCategories.flatMap(c => c.channels).flatMap(id => {
            const channel = ChannelStore.getChannel(id);
            return channel?.isDM() ? channel.getRecipientId() ?? [] : [];
        })];
    },

    getFriendSections(sections: FriendSection[]) {
        const order = settings.store.pinOrder === PinOrder.LastMessage && PrivateChannelSortStore.getPrivateChannelIds();
        if (lastFriendSections?.sections === sections && lastFriendSections.order === order) return lastFriendSections.result;

        const pinned = currentUserCategories.map(category => ({
            key: `vc-pindms-${category.id}`,
            label: category.name,
            color: category.color,
            icon: category.icon,
            collapsed: category.collapsed,
            pinDms: true,
            rows: getCategoryChannels(category).flatMap<FriendSection["rows"][number]>(id => {
                const channel = ChannelStore.getChannel(id);
                if (channel?.isGroupDM()) return settings.store.friendsSidebarGroupDms ? [{ pinDmsChannelId: id }] : [];

                const recipientId = channel?.isDM() && channel.getRecipientId();
                const row = recipientId && FriendRowStore.getRow(recipientId);
                return row ? [row] : [];
            })
        })).filter(s => s.rows.length);

        const pinnedIds = new Set(pinned.flatMap(s => s.rows.map(r => r.userId)));
        const result = [
            ...pinned,
            ...sections
                .map(s => ({ ...s, rows: s.rows.filter(r => !pinnedIds.has(r.userId)) }))
                .filter(s => s.rows.length)
        ];

        lastFriendSections = { sections, order, result };
        return result;
    },

    isFriendSectionCollapsed(section: FriendSection | undefined, collapsed: Set<string>) {
        if (section?.pinDms) return !!section.collapsed;
        return section != null && collapsed.has(section.key);
    },

    toggleFriendSection(key: string) {
        const category = currentUserCategories.find(c => `vc-pindms-${c.id}` === key);
        if (!category) return false;

        collapseCategory(category.id, !category.collapsed);
        return true;
    },

    openFriendSectionMenu(e: React.MouseEvent, section: FriendSection) {
        const category = currentUserCategories.find(c => `vc-pindms-${c.id}` === section.key);
        if (category) openCategoryMenu(e, category);
    },

    renderFriendSidebarChannel({ pinDmsChannelId }: { pinDmsChannelId: string; }) {
        return <FriendSidebarChannel key={pinDmsChannelId} channelId={pinDmsChannelId} />;
    },

    renderFriendSectionIcon({ color, icon }: { color: number; icon?: string; }) {
        if (icon) return <CategoryIcon icon={icon} />;
        return <PinIcon width={16} height={16} fill={`#${color.toString(16).padStart(6, "0")}`} />;
    },

    renderFriendSectionLabel({ label, color }: { label: string; color: number; }) {
        return <span style={{ color: `#${color.toString(16).padStart(6, "0")}` }}>{label}</span>;
    },

    renderCategory: ErrorBoundary.wrap(({ section }: { section: number; }) => {
        const category = getCategoryByIndex(section - 1);
        if (!category) return null;

        return (
            <div
                className="vc-pindmsplus-drag"
                {...dragProps({ type: "category", id: category.id }, (item, after) => item.type === "category"
                    ? dropCategory(item.id, category.id, after)
                    : dropChannel(item.id, category.id))}
            >
            <Clickable
                onClick={() => collapseCategory(category.id, !category.collapsed)}
                onContextMenu={e => openCategoryMenu(e, category)}
            >
                <h2
                    className={classes(headerClasses.privateChannelsHeaderContainer, "vc-pindms-section-container", category.collapsed ? "vc-pindms-collapsed" : "")}
                    style={{ color: `#${category.color.toString(16).padStart(6, "0")}` }}
                >
                    <CategoryIcon icon={category.icon} />
                    <span className={headerClasses.headerText}>
                        {category?.name ?? "uh oh"}
                    </span>
                    <svg className="vc-pindms-collapse-icon" aria-hidden="true" role="img" xmlns="http://www.w3.org/2000/svg" width="24" height="24" fill="none" viewBox="0 0 24 24">
                        <path fill="currentColor" d="M9.3 5.3a1 1 0 0 0 0 1.4l5.29 5.3-5.3 5.3a1 1 0 1 0 1.42 1.4l6-6a1 1 0 0 0 0-1.4l-6-6a1 1 0 0 0-1.42 0Z"></path>
                    </svg>
                </h2>
            </Clickable>
            </div>
        );
    }, { noop: true }),

    renderChannel(sectionIndex: number, index: number, ChannelComponent: React.ComponentType<ChannelComponentProps>) {
        return ErrorBoundary.wrap(() => {
            const { channel, category } = this.getChannel(sectionIndex, index, this.instance.props.channels);

            if (!channel || !category) return null;
            if (this.isChannelHidden(sectionIndex, index)) return null;

            return (
                <div
                    className="vc-pindmsplus-drag"
                    {...dragProps({ type: "dm", id: channel.id }, (item, after) => dropChannel(item.id, category.id, channel.id, after))}
                >
                    <ChannelComponent
                        channel={channel}
                        selected={this.instance.props.selectedChannelId === channel.id}
                    >
                        {channel.id}
                    </ChannelComponent>
                </div>
            );
        }, { noop: true });
    },

    getChannel(sectionIndex: number, index: number, channels: Record<string, Channel>) {
        const category = getCategoryByIndex(sectionIndex - 1);
        if (!category) return { channel: null, category: null };

        const channelId = getCategoryChannels(category)[index];

        return { channel: channels[channelId], category };
    },

    getCategoryChannels(category: Category) {
        return getCategoryChannels(category);
    }
});
