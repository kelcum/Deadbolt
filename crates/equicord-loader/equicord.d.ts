declare namespace Equicord {
    interface Manifest {
        name: string;
        description: string;
        version?: string;
        authors: { name: string; id?: string; }[];
        tags?: string[];
        enabledByDefault?: boolean;
        required?: boolean;
        /** Read at build time and applied by Rust before Phoenix runs, so they can't be computed at runtime. */
        patches?: Patch[];
    }

    type Patch = MatchPatch | SkipPatch;

    interface MatchPatch {
        /** A string Phoenix uses. Only matches inside the function that loads it, or pointing at that function, count. */
        find?: string;
        /** Hex bytes with ?? for any byte. Needs four fixed bytes in a row and must match exactly once. Skipped on a platform without a pattern. */
        match: { windows?: string; linux?: string; };
        /** Hex bytes written over the start of the match, put back when the plugin is disabled. */
        replace: string;
    }

    /** Keeps Phoenix from loading the address of the function that uses `find`: the last
     * conditional branch before that load is removed or made unconditional. One site only. */
    interface SkipPatch {
        find: string;
        skip: "load";
    }

    interface User {
        id: string;
        username: string;
        globalName: string | null;
        /** Avatar hash for cdn.discordapp.com/avatars/<id>/<hash>.png, null for the default avatar. */
        avatar: string | null;
    }

    type Json = string | number | boolean | null | Json[] | { [key: string]: Json; };

    interface OptionBase<T> {
        description?: string;
        /** Shown in place of the key, which is otherwise split at its capitals. */
        displayName?: string;
        placeholder?: string;
        restartNeeded?: boolean;
        /** Functions are asked again whenever one of the plugin's settings changes. */
        hidden?: boolean | ((this: Settings<any>) => boolean);
        disabled?: boolean | ((this: Settings<any>) => boolean);
        /** Asked before a value the user entered is saved. A string is shown as the error. */
        isValid?(this: Settings<any>, value: T): boolean | string;
        onChange?(value: T): void;
    }

    interface StringOption extends OptionBase<string> {
        type: "string";
        default?: string;
        /** The same as type "textarea". */
        multiline?: boolean;
    }

    /** Stored as a decimal string, read as a bigint. */
    interface BigIntOption extends OptionBase<bigint> {
        type: "bigint";
        default?: bigint;
    }

    /** Any JSON, kept and handed back but never shown. */
    interface CustomOption extends OptionBase<any> {
        type: "custom";
        default?: Json;
    }

    /** One line on Phoenix for now. */
    interface TextareaOption extends OptionBase<string> {
        type: "textarea";
        default?: string;
    }

    /** "#rrggbb", or "" for none. */
    interface ColorOption extends OptionBase<string> {
        type: "color";
        default?: string;
    }

    /** A combo like "ctrl+shift+k": ctrl, alt, shift and meta in that order, then one key. "" for none. */
    interface KeybindOption extends OptionBase<string> {
        type: "keybind";
        default?: string;
    }

    interface ListOption extends OptionBase<string[]> {
        type: "list";
        default?: string[];
    }

    interface KeyValueOption extends OptionBase<[string, string][]> {
        type: "keyvalue";
        default?: [string, string][];
        valuePlaceholder?: string;
    }

    /** No value. label defaults to the display name. */
    interface ButtonOption {
        type: "button";
        description?: string;
        displayName?: string;
        label?: string;
        danger?: boolean;
        hidden?: OptionBase<never>["hidden"];
        disabled?: OptionBase<never>["disabled"];
        onClick(this: Settings<any>): void;
    }

    /** No value. The description in a CSS hex color, or muted. */
    interface InfoOption {
        type: "info";
        description: string;
        color?: string;
        hidden?: OptionBase<never>["hidden"];
    }

    interface NumberOption extends OptionBase<number> {
        type: "number";
        default?: number;
    }

    interface BooleanOption extends OptionBase<boolean> {
        type: "boolean";
        default?: boolean;
    }

    interface SelectOption<T extends string | number | boolean = string | number | boolean> extends OptionBase<T> {
        type: "select";
        options: readonly { label: string; value: T; default?: boolean; }[];
        default?: T;
    }

    interface SliderOption extends OptionBase<number> {
        type: "slider";
        markers: readonly number[];
        default?: number;
    }

    type Option =
        | StringOption | NumberOption | BigIntOption | BooleanOption | SelectOption | SliderOption | CustomOption
        | TextareaOption | ColorOption | KeybindOption | ListOption | KeyValueOption | ButtonOption | InfoOption;
    type Options = Record<string, Option>;

    type OptionValue<O extends Option> =
        O extends StringOption | TextareaOption | ColorOption | KeybindOption ? string :
        O extends NumberOption | SliderOption ? number :
        O extends BigIntOption ? bigint :
        O extends BooleanOption ? boolean :
        O extends { options: readonly { value: infer T; }[]; } ? T :
        O extends ListOption ? string[] :
        O extends KeyValueOption ? [string, string][] :
        O extends CustomOption ? any :
        O extends ButtonOption | InfoOption ? undefined :
        never;

    interface ModalField<T> {
        displayName?: string;
        description?: string;
        placeholder?: string;
        value?: T;
        disabled?: boolean;
        /** Shown in red under the field. */
        error?: string;
        /** Gets each value the user enters. The modal keeps it, update() is not needed for it. */
        onChange?(value: T): void;
    }

    type ModalPart =
        | ModalField<string> & { type: "string" | "textarea" | "color" | "keybind"; }
        | ModalField<string[]> & { type: "list"; }
        | ModalField<[string, string][]> & { type: "keyvalue"; valuePlaceholder?: string; }
        | { type: "button"; displayName?: string; description?: string; label: string; danger?: boolean; disabled?: boolean; onClick(): void; }
        | { type: "info"; description: string; color?: string; }
        /** Text in a box that scrolls, back to the last line whenever the lines change. The newest 500 lines are kept. height is 300 unless given (40 to 800). */
        | { type: "log"; lines: string[]; height?: number; };

    interface ModalOptions {
        title: string;
        /** 400, 480 or 680 wide before UI scaling. large unless given. */
        size?: "small" | "medium" | "large";
        /** At most 64 parts. */
        body?: ModalPart[];
        /** At most 4, under the body. A click closes the modal after onClick unless onClick returns false. */
        buttons?: { label: string; danger?: boolean; onClick?(): void | boolean; }[];
        /** Called once the modal is closed, by the user, a button, close() or another modal. */
        onClose?(): void;
    }

    interface ModalHandle {
        close(): void;
        /** Merges options into the ones the modal was opened with and draws it again. */
        update(options: Partial<ModalOptions>): void;
    }

    interface Settings<D extends Options = Options> {
        readonly def: D;
        readonly store: { -readonly [K in keyof D]: OptionValue<D[K]>; };
    }

    /** Event name to payload type. Empty here, declarations elsewhere fill it in. An event not listed gets any.
     * A listed payload can hold only the fields plugins read so far. Add the one you read. */
    interface GatewayEvents {}

    /** Event data is the raw gateway payload, not Discord's Flux shape. */
    type Listener<T = any> = (data: T, event: string) => void | Promise<void>;
    /** Return new data to replace it, false to drop the event, nothing to leave it alone. Answer at once: a promise is ignored. */
    type Interceptor<T = any> = (data: T, event: string) => unknown;

    type Listeners = { [K in keyof GatewayEvents]?: Listener<GatewayEvents[K]>; } & Record<string, Listener>;
    type Interceptors = { [K in keyof GatewayEvents]?: Interceptor<GatewayEvents[K]>; } & Record<string, Interceptor>;

    interface Plugin extends Manifest {
        settings?: Settings<any>;
        start?(): void | Promise<void>;
        stop?(): void;
        /** Runs after Discord has handled the event. "*" matches every event. */
        gateway?: Listeners;
        /** Runs before Discord sees the event. Keep it fast, it holds the event for at most 100 ms. */
        gatewayBefore?: Interceptors;
        /** Runs before a message is sent. Change message.content to rewrite it, return { cancel: true } to stop it. */
        onBeforeMessageSend?(channelId: string, message: Equicord.OutgoingMessage): void | Equicord.Cancel;
        /** Runs before a message edit is saved. Change message.content to rewrite it, return { cancel: true } to stop it. */
        onBeforeMessageEdit?(channelId: string, messageId: string, message: Equicord.EditedMessage): void | Equicord.Cancel;
        /** Rows added to Discord's right click menus while the plugin runs. A function is asked once each time the menu opens. */
        contextMenus?: { [M in keyof MenuContexts]?: MenuItem<MenuContexts[M]>[] | MenuRows<MenuContexts[M]>; };
        /** Slash commands registered while the plugin runs. */
        commands?: Command[];
        /** An icon button in the chat input bar while the plugin runs. */
        chatBarButton?: ChatBarButton;
        /** An icon button in the bar over a hovered message while the plugin runs. */
        messagePopoverButton?: MessagePopoverButton;
        /** Asked once for each message Phoenix shows, on the JS thread. The answer is kept until the message changes or
         * equicord.messages.rerender is called. Answer at once: a promise is ignored. Windows only for now. */
        renderMessage?(message: Equicord.RawMessage, context: Equicord.MessageContext): Equicord.MessageRender | void;
        /** Asked once for each user whose profile popout or full profile Phoenix shows, on the JS thread. The answer is
         * kept until equicord.profiles.rerender is called. Answer at once: a promise is ignored. Windows only for now. */
        renderProfile?(user: Equicord.RawUser, context: Equicord.ProfileContext): Equicord.ProfileRender | void;
        /** Asked once for each user Phoenix shows in a member list, like renderProfile, and for the recipient of each DM
         * in the DM list with type "dm". */
        renderMember?(user: Equicord.RawUser, context: Equicord.MemberContext): Equicord.MemberRender | void;
        /** An icon button in the channel header's toolbar while the plugin runs. */
        headerBarButton?: ChromeButton;
        /** An icon button in the user area at the bottom of the channel list while the plugin runs. */
        userAreaButton?: ChromeButton;
        /** An item in the server list while the plugin runs. */
        serverListItem?: ServerListItem;
        /** Asked once for each guild the server list shows, on the JS thread. The answer is kept until
         * equicord.serverList.rerender is called. Answer at once: a promise is ignored. Windows only for now. */
        renderGuild?(guild: Equicord.RawGuild | { id: string; }): Equicord.GuildRender | void;
        /** Asked once for each text and voice channel of the channel list and each DM of the DM list, on the JS thread.
         * The answer is kept until equicord.channelList.rerender is called. A text row shows it the next time Phoenix
         * builds the list, such as when the guild is opened. Answer at once: a promise is ignored. Windows only for now. */
        renderChannel?(channel: Equicord.RawChannel | { id: string; }, context: Equicord.ChannelContext): Equicord.ChannelRender | void;
    }

    interface ProfileContext {
        userId: string;
        guildId: string | null;
        /** The member in that guild, when equicord.stores knows it. */
        member: RawMember | null;
    }

    interface MemberContext extends ProfileContext {
        /** "dm" in a group DM's member list and the DM list, where guildId is null. */
        type: "guild" | "dm";
    }

    /** Colors are "#rgb" or "#rrggbb". */
    interface ProfileRender {
        /** Blocks at the end of the popout and of the full profile's about section. */
        sections?: ProfileSection[];
        /** A row above the plugin sections, not in Phoenix's own badge row. */
        badges?: ProfileBadge[];
    }

    interface ProfileSection {
        title?: string;
        lines?: (string | { text: string; color?: string; })[];
        buttons?: { label: string; onClick(): void; }[];
    }

    /** Needs text, an icon or an image. tooltip and onClick turn the text into a small button. */
    interface ProfileBadge {
        text?: string;
        /** A Phoenix icon path such as "icons/Star.svg". */
        icon?: string;
        /** An https image URL, drawn 20 px square. */
        image?: string;
        /** The color of the text or icon. */
        color?: string;
        tooltip?: string;
        onClick?(): void;
    }

    interface MemberRender {
        /** Added after the name as plain text in the name's color. */
        decorations?: { text: string; }[];
    }

    /** Values of equicord.commands.ApplicationCommandOptionType: SUB_COMMAND 1, STRING 3, INTEGER 4, BOOLEAN 5,
     * USER 6, CHANNEL 7, ROLE 8, MENTIONABLE 9, NUMBER 10, ATTACHMENT 11. */
    type ApplicationCommandOptionType = 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11;
    /** Values of equicord.commands.ApplicationCommandInputType: BUILT_IN 0, BUILT_IN_TEXT 1. */
    type ApplicationCommandInputType = 0 | 1 | 2 | 3 | 4;

    interface CommandChoice {
        name: string;
        value: string | number;
        label?: string;
        displayName?: string;
    }

    interface CommandOption {
        name: string;
        description: string;
        type: ApplicationCommandOptionType;
        required?: boolean;
        choices?: CommandChoice[];
        /** The options of a SUB_COMMAND. */
        options?: CommandOption[];
        /** A SUB_COMMAND can have its own, the command's runs otherwise. */
        execute?: Command["execute"];
    }

    /** A number for INTEGER and NUMBER, a boolean for BOOLEAN, the id for USER, CHANNEL, ROLE and MENTIONABLE. */
    interface CommandArgument {
        type: ApplicationCommandOptionType;
        name: string;
        value: any;
        focused: undefined;
        options: CommandArgument[];
    }

    interface CommandContext {
        /** Only { id } when equicord.stores does not know the channel. */
        channel: RawChannel;
        guild?: RawGuild;
    }

    /** Typed as `/name value value` or `/name option:value option:"two words"`. The typed message is cancelled and shows as
     * failed until the next frame Phoenix gets removes it. The last string option takes the rest of the text. A choice
     * matches its value or name. */
    interface Command {
        name: string;
        description: string;
        options?: CommandOption[];
        /** BUILT_IN_TEXT, the default, sends the content execute returns. BUILT_IN ignores it. */
        inputType?: ApplicationCommandInputType;
        /** When this returns false the command is left alone and the text is sent as a message. */
        predicate?(ctx: CommandContext): boolean;
        execute(args: CommandArgument[], ctx: CommandContext): void | { content: string; } | Promise<void | { content: string; }>;
    }

    /** What each menu was opened on. An id Phoenix did not give the menu is null. */
    interface MenuContexts {
        /** imageUrl is set when the menu was opened on an image or attachment, linkUrl when it was opened on a link. */
        message: {
            messageId: string | null;
            channelId: string | null;
            authorId?: string | null;
            content?: string;
            imageUrl?: string;
            linkUrl?: string;
        };
        user: { userId: string | null; guildId: string | null; channelId: string | null; };
        channel: { channelId: string | null; };
        thread: { channelId: string | null; };
        gdm: { channelId: string | null; };
        guild: { guildId: string | null; };
    }

    interface ChatBarButton {
        /** A Phoenix icon name such as "Bell" or "icons/Bell.svg". The button is left out when Phoenix has no such icon. */
        icon: string;
        /** Up to 100 characters, shown on hover. */
        tooltip: string;
        onClick(context: ChatBarContext): void | Promise<void>;
        /** Draws the button filled. Asked when the button is added, after each of its clicks and on equicord.chatBar.refresh(). */
        isActive?(): boolean;
    }

    interface ChatBarContext {
        /** The channel last opened in the main window. */
        channelId?: string;
    }

    interface MessagePopoverButton {
        /** A Phoenix icon name such as "Quote" or "icons/Quote.svg". The button is left out when Phoenix has no such icon. */
        icon: string;
        /** Up to 100 characters, read by screen readers. Phoenix shows no tooltip for it. */
        label: string;
        /** The message from equicord.stores when it has it, otherwise only its id and channel. */
        onClick(message: Equicord.RawMessage | { id: string; channel_id?: string; }, context: MessagePopoverContext): void | Promise<void>;
    }

    interface MessagePopoverContext {
        /** The channel last opened in the main window, which the hovered message is in. */
        channelId?: string;
        messageId: string;
    }

    interface ChromeButton {
        /** A Phoenix icon name such as "Bell" or "icons/Bell.svg". The button is left out when Phoenix has no such icon. */
        icon: string;
        /** Up to 100 characters, shown on hover. */
        tooltip: string;
        onClick(context: ChromeContext): void | Promise<void>;
        /** Draws the button filled. Asked when the button is added, after each of its clicks and on refresh(). */
        isActive?(): boolean;
    }

    interface ChromeContext {
        /** The channel last opened in the main window. */
        channelId?: string;
        /** The guild selected in the server list, undefined in DMs. */
        guildId?: string;
    }

    /** An icon button, or a small button with text when it has no icon. */
    interface ServerListItem {
        /** "above" puts it under Home, "below", the default, under the last item of the list. */
        position?: "above" | "below";
        icon?: string;
        /** Up to 100 characters, shown when there is no icon. */
        text?: string;
        /** Up to 100 characters, shown on hover. */
        tooltip: string;
        onClick?(context: ChromeContext): void | Promise<void>;
        /** Draws an icon button filled. */
        isActive?(): boolean;
    }

    /** Colors are "#rgb" or "#rrggbb". */
    interface GuildRender {
        /** Up to 100 characters, drawn over the bottom right of the guild's icon. */
        badge?: string;
        badgeColor?: string;
    }

    interface ChannelContext {
        channelId: string;
        guildId: string | null;
    }

    interface ChannelRender {
        /** Added after the name as plain text in the name's color. color and tooltip are not drawn yet. */
        decorations?: { text: string; color?: string; tooltip?: string; }[];
        /** Removes the row from the list on this client only. Not for DMs. */
        hidden?: boolean;
        /** Shown instead of the channel's name in the list only, up to 100 characters. */
        name?: string;
    }

    /** Asked on the JS thread once each time the menu opens, the rows show from the next frame on. Answer at once: a promise is ignored. */
    type MenuRows<C> = (context: C) => MenuItem<C>[] | MenuItem<C> | undefined;

    type MenuItem<C> = MenuRow<C> | { type: "separator"; visible?(context: C): boolean; };

    interface MenuRow<C> {
        /** Up to 100 characters. */
        label: string;
        /** A radio row unchecks the other rows of its group when clicked. */
        type?: "radio";
        group?: string;
        /** Draws the row red. */
        danger?: boolean;
        /** Makes the row a checkbox, or the checked radio row. A boolean is flipped on click, a function is asked once each time the menu opens. */
        checked?: boolean | ((context: C) => boolean);
        /** Asked once each time the menu opens. False leaves the row out. */
        visible?(context: C): boolean;
        /** Opens a submenu, up to three levels deep. The server menu shows no submenus. */
        children?: MenuItem<C>[];
        /** checked is the row's new state for checkbox and radio rows. */
        onClick?(context: C, checked?: boolean): void | Promise<void>;
    }

    interface MessageContext {
        channelId: string;
        guildId: string | null;
    }

    /** Colors are "#rgb" or "#rrggbb". */
    interface MessageRender {
        /** Shown instead of the message text, drawn with Phoenix's markdown. */
        content?: string;
        /** Shown instead of the author's name, on the first message of a group. */
        authorName?: string;
        decorations?: MessageDecoration[];
        /** Blocks under the message text. */
        accessories?: MessageAccessory[];
    }

    interface MessageDecoration {
        text: string;
        /** "header" adds the text after the author's name, as plain text in the name's color. "body", the default,
         * shows it in a row under the message text, before the accessories. */
        position?: "header" | "body";
        /** A Phoenix icon path such as "icons/Star.svg". Body only. */
        icon?: string;
        /** Body only. */
        color?: string;
        /** Shown on hover. Turns a body decoration into a small button. */
        tooltip?: string;
        /** Turns a body decoration into a small button. */
        onClick?(): void;
    }

    interface MessageAccessory {
        text: string;
        color?: string;
        buttons?: { label: string; onClick(): void; }[];
    }

    interface OutgoingMessage {
        content: string;
        nonce: string;
        /** Added to the flags Discord gets, such as 4096 for a silent message or 4 to hide embeds. */
        flags: number;
    }

    interface EditedMessage {
        content: string;
    }

    /** A cancelled send stays in the chat as a failed message. */
    interface Cancel {
        cancel: boolean;
    }

    interface RequestOptions {
        /** API path without the version, such as /users/@me. */
        url: string;
        query?: Record<string, string | number | boolean | null | undefined>;
        body?: Json;
        headers?: Record<string, string>;
    }

    interface Response<T = any> {
        status: number;
        ok: boolean;
        headers: Record<string, string>;
        body: T;
        text: string;
    }

    type Request = <T = any>(options: RequestOptions | string) => Promise<Response<T>>;

    /** API path to the body a GET of it answers. Empty here, declarations elsewhere fill it in. A path not listed gets any.
     * A listed body can hold only the fields plugins read so far. Add the one you read. */
    interface GetRoutes {}

    interface Get extends Request {
        <K extends keyof GetRoutes>(url: K | `${K}`): Promise<Response<GetRoutes[K]>>;
    }

    interface FetchInit {
        method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
        headers?: Record<string, string>;
        body?: string;
    }

    interface FetchResponse {
        readonly url: string;
        readonly status: number;
        readonly ok: boolean;
        readonly headers: {
            get(name: string): string | null;
            has(name: string): boolean;
        };
        text(): Promise<string>;
        json<T = any>(): Promise<T>;
    }

    /** Discord's raw payload objects, as the gateway sends them. Only the fields plugins read so far are typed. */
    interface Raw {
        [field: string]: any;
    }

    interface RawUser extends Raw {
        id: string;
        username: string;
        global_name?: string | null;
        avatar?: string | null;
        bot?: boolean;
    }

    interface RawGuild extends Raw {
        id: string;
        name?: string;
        owner_id?: string;
        unavailable?: boolean;
    }

    interface RawChannel extends Raw {
        id: string;
        type: number;
        guild_id?: string;
        parent_id?: string | null;
        name?: string | null;
        last_message_id?: string | null;
        recipient_ids?: string[];
        recipients?: RawUser[];
    }

    interface RawMember extends Raw {
        user: RawUser;
        nick?: string | null;
        roles: string[];
    }

    interface RawRole extends Raw {
        id: string;
        name: string;
        position: number;
        permissions: string;
        color?: number;
    }

    interface RawRelationship extends Raw {
        id: string;
        type: number;
        nickname?: string | null;
        user?: RawUser;
    }

    interface RawPresence extends Raw {
        user_id: string;
        status: string;
        activities: Raw[];
        client_status?: Record<string, string>;
    }

    interface RawVoiceState extends Raw {
        user_id: string;
        channel_id: string;
        guild_id?: string;
        session_id?: string;
        self_mute?: boolean;
        self_deaf?: boolean;
    }

    interface RawMessage extends Raw {
        id: string;
        channel_id: string;
        guild_id?: string;
        author: RawUser;
        content: string;
        type: number;
        flags?: number;
    }

    interface RawReadState extends Raw {
        id: string;
        last_message_id?: string | null;
        mention_count?: number;
    }

    /** Names of Discord's permission bits, such as "SEND_MESSAGES". A decimal string of bits works too. */
    type Permission = string | bigint;

    interface SendOptions {
        /** Replies to this message. */
        messageReference?: { message_id: string; channel_id?: string; guild_id?: string; fail_if_not_exists?: boolean; };
        allowedMentions?: { parse?: ("users" | "roles" | "everyone")[]; users?: string[]; roles?: string[]; replied_user?: boolean; };
        flags?: number;
        stickerIds?: string[];
        /** A snowflake from the current time when left out. */
        nonce?: string;
        tts?: boolean;
    }

    interface HistoryQuery {
        limit?: number;
        before?: string;
        after?: string;
        around?: string;
    }

    /** What Equicord has seen on the gateway since READY, with the guilds Phoenix cached. Getters are synchronous, undefined means not known. */
    interface Stores {
        currentUser(): RawUser | undefined;
        /** Falls back to Phoenix's own user cache on Windows. */
        user(userId: string): RawUser | undefined;
        guild(guildId: string): RawGuild | undefined;
        guilds(): RawGuild[];
        channel(channelId: string): RawChannel | undefined;
        /** The guild's channels and threads. */
        channels(guildId: string): RawChannel[];
        /** DMs and group DMs, the latest message first. */
        privateChannels(): RawChannel[];
        dmChannelId(userId: string): string | undefined;
        member(guildId: string, userId: string): RawMember | undefined;
        /** Only the members the gateway has sent, not the whole guild. */
        members(guildId: string): RawMember[];
        role(guildId: string, roleId: string): RawRole | undefined;
        /** Highest first. */
        roles(guildId: string): RawRole[];
        relationship(userId: string): RawRelationship | undefined;
        relationships(): RawRelationship[];
        isFriend(userId: string): boolean;
        isBlocked(userId: string): boolean;
        /** Undefined for offline users. */
        presence(userId: string): RawPresence | undefined;
        voiceState(userId: string): RawVoiceState | undefined;
        voiceStates(channelId: string): RawVoiceState[];
        guildVoiceStates(guildId: string): RawVoiceState[];
        /** The last 50 messages the gateway sent in the channel, oldest first. Phoenix's own history loads are not seen. */
        messages(channelId: string): RawMessage[];
        message(channelId: string, messageId: string): RawMessage | undefined;
        /** Ids of the users typing in the channel now. */
        typingUsers(channelId: string): string[];
        /** Null for the settings of DMs. */
        guildSettings(guildId: string | null): Raw | undefined;
        isGuildMuted(guildId: string | null): boolean;
        /** Only the channel's own mute. */
        isChannelMuted(channelId: string): boolean;
        /** Muted by the channel, its category or its guild. */
        isMuted(channelId: string): boolean;
        readState(channelId: string): RawReadState | undefined;
        hasUnread(channelId: string): boolean;
        /** Decimal bits in a guild channel, for the signed in user when no user is given. Undefined outside guilds or for unknown members. */
        permissions(channelId: string, userId?: string): string | undefined;
        guildPermissions(guildId: string, userId?: string): string | undefined;
        can(permission: Permission, channelId: string, userId?: string): boolean;
    }

    interface Modifiers {
        ctrl: boolean;
        alt: boolean;
        shift: boolean;
        /** The Windows or Command key. */
        meta: boolean;
    }

    /** key is GPUI's lowercase name: "k", "1", "f9", "escape", "enter", "space", "backspace", "up", "pageup". */
    interface KeyEvent extends Modifiers {
        key: string;
    }

    interface Keybind {
        /** Like "ctrl+shift+k". Modifiers are ctrl, alt, shift and meta (or cmd, win). */
        keys: string;
        onPress(event: KeyEvent): void;
        /** Keeps the key from Phoenix, so a text input does not type it either. */
        preventDefault?: boolean;
    }

    interface DesktopNotification {
        title: string;
        body?: string;
        /** An https URL of an image, downloaded before the notification shows. */
        icon?: string;
        onClick?(): void;
    }

    /** Rust functions registered with plugins::natives. Missing when the patch behind one failed. */
    interface Natives {
        setSilentTyping?(enabled: boolean): void;
        showToast?(text: string): void;
    }
}

declare const equicord: {
    readonly name: string;
    readonly manifest: Equicord.Manifest;
    readonly OptionType: {
        readonly STRING: "string";
        readonly NUMBER: "number";
        readonly BIGINT: "bigint";
        readonly BOOLEAN: "boolean";
        readonly SELECT: "select";
        readonly SLIDER: "slider";
        readonly CUSTOM: "custom";
        readonly TEXTAREA: "textarea";
        readonly COLOR: "color";
        readonly KEYBIND: "keybind";
        readonly LIST: "list";
        readonly KEYVALUE: "keyvalue";
        readonly BUTTON: "button";
        readonly INFO: "info";
    };
    definePlugin(plugin: Equicord.Plugin): void;
    definePluginSettings<const D extends Equicord.Options>(def: D): Equicord.Settings<D>;
    readonly log: {
        info(...args: unknown[]): void;
        warn(...args: unknown[]): void;
        error(...args: unknown[]): void;
    };
    readonly storage: {
        get<T = any>(key: string, fallback?: T): T;
        set(key: string, value: Equicord.Json): void;
        delete(key: string): void;
    };
    /** Both return a function that removes the handler. Handlers are removed when the plugin stops. */
    readonly gateway: {
        on<E extends string>(event: E, handler: Equicord.Listener<E extends keyof Equicord.GatewayEvents ? Equicord.GatewayEvents[E] : any>): () => void;
        before<E extends string>(event: E, handler: Equicord.Interceptor<E extends keyof Equicord.GatewayEvents ? Equicord.GatewayEvents[E] : any>): () => void;
        /** Makes Phoenix take in an event as if the gateway had sent it, only in this client. It lands with the next frame
         * Phoenix gets, so it can take until the next heartbeat. Only MESSAGE_CREATE, MESSAGE_UPDATE, MESSAGE_DELETE,
         * MESSAGE_DELETE_BULK, MESSAGE_REACTION_ADD, MESSAGE_REACTION_REMOVE, TYPING_START and PRESENCE_UPDATE. Throws when
         * the gateway hook is missing or 64 events are already waiting. */
        dispatch<E extends string>(event: E, data: E extends keyof Equicord.GatewayEvents ? Equicord.GatewayEvents[E] : any): void;
    };
    /** Rejects when the status is not 2xx. The error has the response fields on it. */
    readonly RestAPI: {
        readonly get: Equicord.Get;
        readonly post: Equicord.Request;
        readonly put: Equicord.Request;
        readonly patch: Equicord.Request;
        readonly del: Equicord.Request;
    };
    readonly native: Equicord.Natives;
    readonly messages: {
        /** Runs before a message is sent. Keep it fast, the send waits at most 100 ms. Returns a function that removes it. */
        onBeforeSend(
            handler: (channelId: string, message: Equicord.OutgoingMessage) => void | Equicord.Cancel,
        ): () => void;
        /** Runs before a message edit is saved. Keep it fast, the edit waits at most 100 ms. Returns a function that removes it. */
        onBeforeEdit(
            handler: (channelId: string, messageId: string, message: Equicord.EditedMessage) => void | Equicord.Cancel,
        ): () => void;
        /** These call Discord's API through RestAPI. Only on a user action, never on their own. */
        send(channelId: string, content: string, options?: Equicord.SendOptions): Promise<Equicord.RawMessage>;
        edit(channelId: string, messageId: string, edit: string | Equicord.Raw): Promise<Equicord.RawMessage>;
        delete(channelId: string, messageId: string): Promise<void>;
        /** The emoji is the unicode character, or name:id for a custom one. */
        react(channelId: string, messageId: string, emoji: string): Promise<void>;
        unreact(channelId: string, messageId: string, emoji: string, userId?: string): Promise<void>;
        fetch(channelId: string, query?: Equicord.HistoryQuery): Promise<Equicord.RawMessage[]>;
        /** Asks renderMessage again for one message, or for every message when no id is given. */
        rerender(messageId?: string): void;
    };
    /** Phoenix's own navigation, voice toggles, clipboard and browser. An action runs on Phoenix's main thread
     * shortly after the call, and throws when it is missing on this build. Windows only for now. */
    readonly actions: {
        /** The channel last opened in the main window, undefined until one is opened. */
        getChannelId(): string | undefined;
        /** Runs when a channel is opened. Returns a function that removes it. */
        onChannelSelect(handler: (channelId: string, messageId?: string) => void): () => void;
        /** Give the guild for a server channel, leave it out for a DM. */
        openChannel(channelId: string, guildId?: string): void;
        jumpToMessage(channelId: string, messageId: string, guildId?: string): void;
        /** Opens the DM with a user, and creates it when there is none yet. */
        openDm(userId: string): void;
        copyToClipboard(text: string): void;
        /** http and https URLs only, opened in the default browser without Discord's link warning. */
        openUrl(url: string): void;
        toggleSelfMute(): void;
        toggleSelfDeaf(): void;
        /** The guild the main window shows, undefined on Home and until one is shown. */
        getGuildId(): string | undefined;
        /** Runs when the main window changes guild, with undefined for Home. Returns a function that removes it. */
        onGuildSelect(handler: (guildId?: string) => void): () => void;
        /** From the signed in user's voice state on the gateway, so a call on another device counts too. */
        getVoiceChannelId(): string | undefined;
        /** Joins, or switches to, a voice channel as Phoenix's channel list does. */
        joinVoiceChannel(channelId: string): void;
        leaveVoiceChannel(): void;
        /** Phoenix's status menu offers expiries of 15 minutes, 1 hour, 8 hours, 1 day and 3 days. */
        setStatus(status: "online" | "idle" | "dnd" | "invisible", expiresInMs?: number): void;
        /** An empty text without an emoji clears it. A string emoji is a unicode emoji. */
        setCustomStatus(
            text: string,
            options?: { emoji?: string | { id: string; name: string }; clearAfter?: "today" | "4h" | "1h" | "30m" }
        ): void;
        /** The sounds bundled with Phoenix, such as "message1" and "user_join". */
        soundNames(): string[];
        /** Plays a bundled sound as Phoenix does, so the user's sound settings apply. */
        playSound(name: string): void;
        /** Plays MP3, Ogg Vorbis or WAV from an https URL or bytes on Phoenix's sound output.
         * Volume runs from 0 to 1, where 1 is as loud as Phoenix's own sounds at full volume. */
        playAudio(source: string | Uint8Array | ArrayBuffer | number[], volume?: number): Promise<void>;
        /** The clipboard's text, undefined when it holds none. */
        readClipboard(): Promise<string | undefined>;
    };
    /** The chat input of the channel open in the main window. Edits run on Phoenix's main thread shortly after the call,
     * as a paste would, and throw when no chat input was drawn yet or it is missing on this build. Windows only for now. */
    readonly composer: {
        /** The text as of the last frame Phoenix drew the input, undefined before it drew one. */
        getText(): string | undefined;
        /** Replaces all of the text. */
        setText(text: string): void;
        /** Replaces the selection, or inserts at the cursor. */
        insertText(text: string): void;
    };
    /** Users Phoenix has cached or Equicord saw on the gateway, and the signed in user. Undefined for anyone else. */
    /** Appends rows to the end of a menu, after a separator. At most 32 per menu. Returns a function that removes the row.
     * A function, or a row with a visible or checked function, is asked once each time the menu opens.
     * Rows are removed when the plugin stops. Windows only for now. */
    readonly contextMenu: {
        add<M extends keyof Equicord.MenuContexts>(
            menu: M,
            item: Equicord.MenuItem<Equicord.MenuContexts[M]> | Equicord.MenuRows<Equicord.MenuContexts[M]>,
        ): () => void;
    };
    /** Icon buttons after Phoenix's own at the end of the chat input, at most 16. Removed when the plugin stops.
     * Windows only for now. */
    readonly chatBar: {
        /** Returns a function that removes the button. */
        add(button: Equicord.ChatBarButton): () => void;
        /** Asks isActive of every button of the plugin again. */
        refresh(): void;
    };
    /** Icon buttons before More in the bar over a hovered message, at most 16. Removed when the plugin stops.
     * Windows only for now. */
    readonly messagePopover: {
        /** Returns a function that removes the button. */
        add(button: Equicord.MessagePopoverButton): () => void;
    };
    readonly profiles: {
        /** Asks renderProfile and renderMember again for one user, or for every user when no id is given. */
        rerender(userId?: string): void;
    };
    /** Icon buttons after Phoenix's own in the channel header's toolbar, at most 16. Removed when the plugin stops.
     * Windows only for now. */
    readonly headerBar: {
        /** Returns a function that removes the button. */
        add(button: Equicord.ChromeButton): () => void;
        /** Asks isActive of every button of the plugin again. */
        refresh(): void;
    };
    /** A row of icon buttons at the bottom of the user area, at most 16. Removed when the plugin stops.
     * Windows only for now. */
    readonly userArea: {
        /** Returns a function that removes the button. */
        add(button: Equicord.ChromeButton): () => void;
        refresh(): void;
    };
    /** Items under Home and at the end of the server list, at most 16 in each place. Removed when the plugin stops.
     * Windows only for now. */
    readonly serverList: {
        /** Returns a function that removes the item. */
        add(item: Equicord.ServerListItem): () => void;
        refresh(): void;
        /** Asks renderGuild again for one guild, or for every guild when no id is given. */
        rerender(guildId?: string): void;
    };
    readonly channelList: {
        /** Asks renderChannel again for one channel, or for every channel when no id is given. */
        rerender(channelId?: string): void;
    };
    /** Keys pressed while a Phoenix window is focused, not a global shortcut. Keybinds are removed when the plugin stops.
     * Windows and Linux. */
    readonly keybinds: {
        /** Runs once per press, not again while the key repeats. At most 64 keybinds over all plugins.
         * Returns a function that removes it. */
        add(keybind: Equicord.Keybind): () => void;
        /** Every key going down or up. Observe only. Returns a function that removes the handler. */
        onKey(handler: (event: Equicord.KeyEvent & { type: "down" | "up"; repeat?: boolean }) => void): () => void;
        /** The modifiers held at the last key or click in a Phoenix window, for a click handler that checks shift or ctrl. */
        modifiers(): Equicord.Modifiers;
    };
    readonly notifications: {
        /** A notification from the operating system through Phoenix's own path, like a message notification.
         * onClick runs when it is clicked. Windows only for now. */
        show(notification: Equicord.DesktopNotification): void;
        /** Phoenix's toast at the top of the window. Windows and Linux. */
        toast(text: string): void;
    };
    /** Users Phoenix has cached, and the signed in user. Undefined for anyone else. */
    readonly users: {
        get(id: string): Equicord.User | undefined;
    };
    readonly stores: Equicord.Stores;
    /** One plugin modal shows at a time, opening one closes the one before. Throws when the options are refused
     * or Phoenix can't show it. Windows only for now. */
    readonly modal: {
        open(options: Equicord.ModalOptions): Equicord.ModalHandle;
    };
    /** Commands of other plugins are not checked for clashes, the first plugin to answer a send wins. */
    readonly commands: {
        /** Throws when the plugin already has a command of that name. Returns a function that removes it. */
        register(command: Equicord.Command): () => void;
        unregister(name: string): boolean;
        /** Shows a message only this client sees, from the bot "Equicord" unless message.author says otherwise. It goes through
         * gateway.dispatch, so it lands with the next frame Phoenix gets. */
        sendBotMessage(channelId: string, message: Partial<Equicord.RawMessage>): Equicord.RawMessage;
        findOption<T = any>(args: Equicord.CommandArgument[], name: string): T | undefined;
        findOption<T>(args: Equicord.CommandArgument[], name: string, fallbackValue: T): T;
        readonly ApplicationCommandOptionType: {
            readonly SUB_COMMAND: 1;
            readonly SUB_COMMAND_GROUP: 2;
            readonly STRING: 3;
            readonly INTEGER: 4;
            readonly BOOLEAN: 5;
            readonly USER: 6;
            readonly CHANNEL: 7;
            readonly ROLE: 8;
            readonly MENTIONABLE: 9;
            readonly NUMBER: 10;
            readonly ATTACHMENT: 11;
        };
        readonly ApplicationCommandInputType: {
            readonly BUILT_IN: 0;
            readonly BUILT_IN_TEXT: 1;
            readonly BUILT_IN_INTEGRATION: 2;
            readonly BOT: 3;
            readonly PLACEHOLDER: 4;
        };
        readonly OptionalMessageOption: Equicord.CommandOption;
        readonly RequiredMessageOption: Equicord.CommandOption;
    };
};

declare const console: Pick<typeof equicord.log, "info" | "warn" | "error"> & {
    log(...args: unknown[]): void;
    debug(...args: unknown[]): void;
};
declare function setTimeout(fn: (...args: any[]) => void, delay?: number, ...args: any[]): number;
declare function setInterval(fn: (...args: any[]) => void, delay?: number, ...args: any[]): number;
declare function clearTimeout(id?: number): void;
declare function clearInterval(id?: number): void;

/** Only https:// URLs, sent without Discord's token. Resolves for any status like the web fetch. Windows only for now. */
declare function fetch(url: string | URL, init?: Equicord.FetchInit): Promise<Equicord.FetchResponse>;

declare class URL {
    constructor(url: string | URL, base?: string | URL);
    static canParse(url: string | URL, base?: string | URL): boolean;
    static parse(url: string | URL, base?: string | URL): URL | null;
    href: string;
    readonly origin: string;
    protocol: string;
    username: string;
    password: string;
    host: string;
    hostname: string;
    port: string;
    pathname: string;
    search: string;
    hash: string;
    readonly searchParams: URLSearchParams;
    toString(): string;
    toJSON(): string;
}

declare class URLSearchParams {
    constructor(init?: string | URLSearchParams | Record<string, string> | Iterable<readonly [string, string]>);
    readonly size: number;
    append(name: string, value: string): void;
    delete(name: string, value?: string): void;
    get(name: string): string | null;
    getAll(name: string): string[];
    has(name: string, value?: string): boolean;
    set(name: string, value: string): void;
    sort(): void;
    forEach(fn: (value: string, name: string, params: URLSearchParams) => void, self?: unknown): void;
    entries(): IterableIterator<[string, string]>;
    keys(): IterableIterator<string>;
    values(): IterableIterator<string>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
    toString(): string;
}

declare class TextEncoder {
    readonly encoding: "utf-8";
    encode(text?: string): Uint8Array;
}

declare class TextDecoder {
    constructor(label?: string, options?: { fatal?: boolean; ignoreBOM?: boolean; });
    readonly encoding: "utf-8";
    decode(input?: ArrayBuffer | ArrayBufferView): string;
}

declare function atob(data: string): string;
declare function btoa(data: string): string;
