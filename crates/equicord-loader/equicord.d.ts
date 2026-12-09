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
        restartNeeded?: boolean;
        hidden?: boolean;
        onChange?(value: T): void;
    }

    interface StringOption extends OptionBase<string> {
        type: "string";
        default?: string;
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

    type Option = StringOption | NumberOption | BooleanOption | SelectOption | SliderOption;
    type Options = Record<string, Option>;

    type OptionValue<O extends Option> =
        O extends StringOption ? string :
        O extends NumberOption | SliderOption ? number :
        O extends BooleanOption ? boolean :
        O extends { options: readonly { value: infer T; }[]; } ? T :
        never;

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
        readonly BOOLEAN: "boolean";
        readonly SELECT: "select";
        readonly SLIDER: "slider";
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
    };
    /** Users Phoenix has cached, and the signed in user. Undefined for anyone else. */
    readonly users: {
        get(id: string): Equicord.User | undefined;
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
