import { findGroupChildrenByChildId } from "@api/ContextMenu";
import { pickFiles, pickJson } from "@api/Files";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, PermissionStore, SelectedChannelStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const SERVICE_OPTIONS = [
    { label: "Zipline", value: "zipline" },
    { label: "E-Z Host", value: "ezhost" },
    { label: "Nest", value: "nest" },
    { label: "Encrypting.host", value: "encryptinghost" },
    { label: "S3-Compatible", value: "s3" },
    { label: "Catbox.moe", value: "catbox", default: true },
    { label: "0x0.st", value: "0x0" },
    { label: "Litterbox", value: "litterbox" },
    { label: "GoFile", value: "gofile" },
    { label: "tmpfiles.org", value: "tmpfiles" },
    { label: "buzzheavier.com", value: "buzzheavier" },
    { label: "temp.sh", value: "tempsh" },
    { label: "filebin.net", value: "filebin" },
    { label: "PixelVault", value: "pixelvault" },
    { label: "PixelDrain", value: "pixeldrain" },
    { label: "ShareX Custom Uploader", value: "sharex" },
    { label: "WebDAV (Nextcloud/Owncloud)", value: "webdav" },
] as const;

const SERVICE_LABELS: Record<string, string> = {
    zipline: "Zipline",
    nest: "Nest",
    ezhost: "E-Z Host",
    encryptinghost: "Encrypting.host",
    s3: "S3-Compatible",
    catbox: "Catbox",
    "0x0": "0x0.st",
    litterbox: "Litterbox",
    sharex: "ShareX Custom Uploader",
    gofile: "GoFile",
    tmpfiles: "tmpfiles.org",
    buzzheavier: "buzzheavier.com",
    tempsh: "temp.sh",
    filebin: "filebin.net",
    pixelvault: "PixelVault",
    pixeldrain: "PixelDrain",
    webdav: "WebDAV",
};

const DEFAULT_FALLBACK_ORDER = [
    "zipline", "ezhost", "nest", "encryptinghost", "s3", "catbox", "0x0",
    "litterbox", "gofile", "tmpfiles", "buzzheavier", "tempsh", "filebin",
    "pixelvault", "pixeldrain", "webdav", "sharex",
].join(",");

const VIDEO_EXTS = new Set(["mp4", "webm", "mov", "mkv", "avi", "m4v"]);

interface ShareXConfig {
    Version?: string;
    Name?: string;
    DestinationType?: string;
    RequestMethod?: string;
    RequestURL?: string;
    Headers?: Record<string, string | number | boolean>;
    Body?: string;
    FileFormName?: string;
    Arguments?: Record<string, string | number | boolean>;
    URL?: string;
    ErrorMessage?: string;
}

function getNestedValue(data: unknown, path: string): unknown {
    const segments = path.replace(/\[(\d+)\]/g, ".$1").split(".").filter(Boolean);
    let current: unknown = data;
    for (const seg of segments) {
        if (!current || typeof current !== "object" || !(seg in current)) return undefined;
        current = (current as Record<string, unknown>)[seg];
    }
    return current;
}

function parseShareXConfig(raw: string): ShareXConfig {
    const normalized = raw.replace(/^\uFEFF/, "").trim();
    if (!normalized) throw new Error("ShareX config is required");
    let parsed: unknown;
    try {
        parsed = JSON.parse(normalized);
    } catch {
        throw new Error("Invalid ShareX JSON");
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw new Error("ShareX config must be a JSON object");
    }
    const cfg = parsed as ShareXConfig;
    if (!cfg.RequestURL || typeof cfg.RequestURL !== "string") {
        throw new Error("ShareX RequestURL is required");
    }
    if (cfg.DestinationType) {
        const dests = cfg.DestinationType.split(",").map(s => s.trim()).filter(Boolean);
        if (dests.length > 0 && !dests.includes("FileUploader") && !dests.includes("ImageUploader")) {
            throw new Error("ShareX DestinationType must include FileUploader or ImageUploader");
        }
    }
    return cfg;
}

function resolveShareXTemplate(template: string | undefined, responseText: string, responseJson: unknown): string | undefined {
    if (!template) return undefined;
    let out = template.trim();
    if (!out) return undefined;
    out = out.replace(/\$response\$|\{response\}/g, responseText);
    out = out.replace(/\$json:([^$]+)\$|\{json:([^}]+)\}/g, (_, a: string, b: string) => {
        const val = getNestedValue(responseJson, a || b);
        return val == null ? "" : String(val);
    });
    return out;
}

function getServiceLabel(service = String(settings.store.serviceType || "catbox")): string {
    return SERVICE_LABELS[service] ?? service;
}

function getUrlExtension(url: string): string | undefined {
    const pathname = URL.parse(url)?.pathname ?? url;
    const base = pathname.split("/").pop() ?? "";
    const dot = base.lastIndexOf(".");
    if (dot < 1 || dot === base.length - 1) return undefined;
    const ext = base.slice(dot + 1).toLowerCase();
    return ext.length <= 10 ? ext : undefined;
}

function isAllowedUrlFileType(url: string): boolean {
    const raw = (settings.store.uploadAllowedFileTypes || "").trim();
    if (!raw) return true;
    const allowed = new Set(raw.split(/[\s,;]+/).map(s => s.trim().toLowerCase()).filter(Boolean));
    if (allowed.size === 0) return true;
    const ext = getUrlExtension(url);
    return ext !== undefined && allowed.has(ext);
}

function toProxiedUrl(url: string): string {
    const proxy = (settings.store.corsProxyUrl || "").trim().replace(/\/+$/, "");
    if (!proxy || proxy === "none" || url.startsWith(`${proxy}?url=`)) return url;
    return `${proxy}?url=${encodeURIComponent(url)}`;
}

function finalizeUrl(rawUrl: string): string {
    let url = rawUrl.trim();
    if (settings.store.stripQueryParams) {
        const parsed = URL.parse(url);
        if (parsed) {
            parsed.search = "";
            url = parsed.href;
        }
    }
    if (settings.store.embedProxyEnabled) {
        const ext = getUrlExtension(url);
        if (ext && VIDEO_EXTS.has(ext)) {
            if (settings.store.embedProxyService === "nfp") {
                url = `https://discord.nfp.is/?v=${encodeURIComponent(url)}`;
            } else if (settings.store.corsProxyUrl?.trim()) {
                const proxy = settings.store.corsProxyUrl.trim().replace(/\/+$/, "");
                url = `${proxy}?url=${encodeURIComponent(url)}`;
            }
        }
    }
    return url;
}

type UploadFile = { name: string; bytes: Uint8Array; };
type UploadSource = string | UploadFile;

const supported = new Set([
    "webdav", "encryptinghost", "filebin",
    "catbox", "litterbox", "sharex", "zipline", "nest", "ezhost", "pixelvault",
    "0x0", "gofile", "tmpfiles", "tempsh", "pixeldrain", "buzzheavier",
]);

function multipart(file: UploadFile, field: string, fields: Record<string, string>, headers: Record<string, string>) {
    const boundary = "----Equicord" + Date.now().toString(36) + Math.random().toString(36).slice(2);
    const encoder = new TextEncoder();
    const quote = (value: string) => value.replace(/["\\\r\n]/g, "_");
    let header = "";
    for (const [key, value] of Object.entries(fields)) {
        header += '--' + boundary + '\r\nContent-Disposition: form-data; name="' + quote(key) + '"\r\n\r\n' + value + '\r\n';
    }
    header += '--' + boundary + '\r\nContent-Disposition: form-data; name="' + quote(field) + '"; filename="' + quote(file.name) + '"\r\nContent-Type: application/octet-stream\r\n\r\n';
    const prefix = encoder.encode(header);
    const suffix = encoder.encode("\r\n--" + boundary + "--\r\n");
    const body = new Uint8Array(prefix.length + file.bytes.length + suffix.length);
    body.set(prefix);
    body.set(file.bytes, prefix.length);
    body.set(suffix, prefix.length + file.bytes.length);
    headers["Content-Type"] = "multipart/form-data; boundary=" + boundary;
    return body;
}

function uploadName(name: string) {
    return settings.store.preserveOriginalFilename ? name : "upload." + (getUrlExtension(name) ?? "bin");
}

let generation = 0;

async function fileFromUrl(url: string): Promise<UploadFile> {
    const session = generation;
    const response = await fetch(url);
    if (!response.ok) throw new Error("Could not download the selected attachment");
    const name = URL.parse(url)?.pathname.split("/").pop() || "upload";
    const bytes = await response.bytes();
    if (generation !== session) throw new Error("Upload canceled");
    return { name: uploadName(name), bytes };
}

function required(value: string, label: string) {
    if (!value.trim()) throw new Error(label + " is required");
    return value.trim();
}

async function sendUpload(url: string, options: Equicord.FetchInit) {
    if (!/^https:\/\/\S+$/i.test(url)) throw new Error("The upload endpoint must use HTTPS");
    const response = await fetch(url, options);
    if (!response.ok) throw new Error("Upload failed (HTTP " + response.status + ")");
    return (await response.text()).trim();
}

async function shareX(source: UploadSource): Promise<string> {
    const cfg = parseShareXConfig(settings.store.sharexConfig);
    const mode = (cfg.Body || "MultipartFormData").toLowerCase();
    const method = (cfg.RequestMethod || "POST").toUpperCase();
    if (method !== "POST" && method !== "PUT" && method !== "PATCH") throw new Error("Unsupported ShareX request method");
    const name = typeof source === "string" ? uploadName(URL.parse(source)?.pathname.split("/").pop() || "upload") : source.name;
    const resolve = (value: string | number | boolean) => String(value)
        .replace(/\$filename\$|\{filename\}/g, () => name)
        .replace(/\$input\$|\{input\}/g, () => typeof source === "string" ? source : name);
    const headers: Record<string, string> = {};
    for (const [key, value] of Object.entries(cfg.Headers ?? {})) headers[key.toLowerCase()] = resolve(value);
    const fields: Record<string, string> = {};
    for (const [key, value] of Object.entries(cfg.Arguments ?? {})) fields[key] = resolve(value);

    let body: string | Uint8Array;
    if (mode === "json") {
        headers["content-type"] ??= "application/json";
        body = JSON.stringify(fields);
    } else {
        const file = typeof source === "string" ? await fileFromUrl(source) : source;
        if (mode === "binary") body = file.bytes;
        else if (mode === "multipartformdata" || mode === "formdata") {
            delete headers["content-type"];
            body = multipart(file, cfg.FileFormName || "file", fields, headers);
        } else throw new Error("Unsupported ShareX body type");
    }
    const text = await sendUpload(cfg.RequestURL!.trim(), { method, headers, body });
    let json: unknown;
    try { json = JSON.parse(text); } catch { /* Plain text response. */ }
    return resolveShareXTemplate(cfg.URL, text, json)?.trim() || String(getNestedValue(json, "url") ?? text);
}

async function tryUploadViaService(service: string, source: UploadSource): Promise<string> {
    const s = settings.store;
    if (service === "pixelvault" || service === "encryptinghost") {
        const vault = service === "pixelvault";
        const key = (vault ? settings.store.pixelVaultKey : settings.store.encryptingHostKey).trim();
        if (!key) throw new Error(`Enter a ${getServiceLabel(service)} upload key`);
        const headers: Record<string, string> = {};
        const fields: Record<string, string> = {};
        if (vault) {
            headers.Authorization = key;
        } else {
            const domains = JSON.parse(settings.store.encryptingHostDomains || "[]");
            if (!Array.isArray(domains) || !domains.length || domains.some(d => typeof d !== "string" || !d.trim())) {
                throw new Error("Enter a JSON list of Encrypting.host domains");
            }
            if (!equicord.native.randomHex) throw new Error("Random passwords unavailable");
            fields.password = equicord.native.randomHex(16);
            fields.userKey = key;
            fields.urlStyle = settings.store.encryptingHostUrlStyle;
            fields.domains = JSON.stringify(domains.map(domain => domain.trim()));
            if (settings.store.encryptingHostTitle) fields.title = settings.store.encryptingHostTitle;
            if (settings.store.encryptingHostColor) fields.color = settings.store.encryptingHostColor;
            if (settings.store.encryptingHostFakelink) fields.fakelink = settings.store.encryptingHostFakelink;
        }
        const file = typeof source === "string" ? await fileFromUrl(source) : source;
        const body = multipart(file, "file", fields, headers);
        const res = await fetch(vault ? "https://pixelvault.co/" : "https://encrypting.host/upload", {
            method: "POST",
            headers,
            body,
        });
        if (!res.ok) throw new Error(`${getServiceLabel(service)} returned HTTP ${res.status}`);
        const text = (await res.text()).trim();
        const data = text.startsWith("{") ? JSON.parse(text) : undefined;
        const url = URL.parse(data?.resource || data?.url || text);
        if (url?.protocol !== "https:" || !url.hostname || url.username || url.password) throw new Error("Invalid upload URL");
        return url.href;
    }

    if (service === "webdav") {
        const { webdavUrl, webdavDirectory, webdavUsername, webdavPassword, webdavServerType, webdavShareType } = settings.store;
        const base = URL.parse(webdavUrl.trim());
        if (base?.protocol !== "https:" || !base.hostname || base.username || base.password || base.search || base.hash) {
            throw new Error("Enter an HTTPS WebDAV folder URL without credentials or query parameters");
        }
        const headers: Record<string, string> = {};
        if (webdavUsername || webdavPassword) {
            if (!webdavUsername || !webdavPassword || webdavUsername.includes(":")) throw new Error("Check WebDAV credentials");
            const credentials = new TextEncoder().encode(`${webdavUsername}:${webdavPassword}`);
            headers.Authorization = `Basic ${btoa(String.fromCharCode(...credentials))}`;
        }
        const file = typeof source === "string" ? await fileFromUrl(source) : source;
        const name = file.name;
        const parts = [...webdavDirectory.split("/").filter(Boolean), name];
        if (parts.some(part => !part || part === "." || part === ".." || /[\\/\x00-\x1f]/.test(part))) {
            throw new Error("Invalid WebDAV path");
        }
        const path = parts.map(encodeURIComponent).join("/");
        const url = `${base.href.replace(/\/+$/, "")}/${path}`;
        const put = await fetch(url, {
            method: "PUT",
            headers: { ...headers, "Content-Type": "application/octet-stream", "If-None-Match": "*" },
            body: file.bytes,
        });
        if (put.status === 412) throw new Error("A file with this name already exists");
        if (!put.ok) throw new Error(`WebDAV returned HTTP ${put.status}`);
        if (webdavServerType === "generic") return url;

        const ownCloud = webdavServerType === "owncloud";
        const root = base.origin + (base.pathname.match(/^(.*?)\/remote\.php\//)?.[1] ?? "");
        const share = await fetch(`${root}/ocs/${ownCloud ? "v1" : "v2"}.php/apps/files_sharing/api/v1/shares?format=json`, {
            method: "POST",
            headers: { ...headers, "OCS-APIRequest": "true", "Content-Type": "application/x-www-form-urlencoded" },
            body: new URLSearchParams({ path: "/" + parts.join("/"), shareType: "3", permissions: "1" }).toString(),
        });
        const result = await share.json<any>().catch(() => null);
        const data = result?.ocs?.data;
        if (!share.ok || !data?.token || result.ocs.meta?.status === "failure") {
            throw new Error("File uploaded but no public link was created");
        }
        const token = encodeURIComponent(data.token);
        const direct = `${root}/${ownCloud ? "remote.php/dav/public-files" : "public.php/dav/files"}/${token}`;
        if (webdavShareType === "direct-download") return direct;
        if (webdavShareType === "markdown") return `[${name.replace(/[\[\]\\]/g, "\\$&")}](${direct})`;
        const page = data.url && URL.parse(data.url);
        return page?.origin === base.origin && !page.username && !page.password ? page.href : `${root}/s/${token}`;
    }

    if (service === "filebin") {
        const file = typeof source === "string" ? await fileFromUrl(source) : source;
        const bin = `eq${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
        const url = `https://filebin.net/${bin}/${encodeURIComponent(file.name)}`;
        const res = await fetch(toProxiedUrl(url), { method: "POST", body: file.bytes });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        return url;
    }

    if (service === "sharex") return shareX(source);
    const headers: Record<string, string> = {};
    const fields: Record<string, string> = {};
    let url: string;
    let field = "file";
    switch (service) {
        case "catbox":
        case "litterbox": {
            const litter = service === "litterbox";
            url = litter ? "https://litterbox.catbox.moe/resources/internals/api.php" : "https://catbox.moe/user/api.php";
            if (litter) fields.time = s.litterboxExpiry || "24h";
            else if (s.catboxUserhash) fields.userhash = s.catboxUserhash;
            if (typeof source === "string") {
                const body = new URLSearchParams({ ...fields, reqtype: "urlupload", url: source }).toString();
                headers["Content-Type"] = "application/x-www-form-urlencoded";
                return sendUpload(toProxiedUrl(url), { method: "POST", headers, body });
            }
            url = toProxiedUrl(url);
            field = "fileToUpload";
            fields.reqtype = "fileupload";
            break;
        }
        case "zipline":
            url = required(s.serviceUrl, "Zipline URL").replace(/\/+$/, "") + "/api/upload";
            headers.Authorization = required(s.ziplineToken, "Zipline token");
            if (s.folderId) headers["x-zipline-folder"] = s.folderId;
            if (s.ziplineStripExtension) headers["x-zipline-extensionless"] = "true";
            if (s.ziplineOriginalName) headers["x-zipline-original-name"] = "true";
            break;
        case "nest":
            url = "https://nest.rip/api/files/upload";
            headers.Authorization = required(s.nestToken, "Nest token");
            break;
        case "ezhost":
            url = "https://api.e-z.host/files";
            headers.key = required(s.ezHostKey, "E-Z Host key");
            break;
        case "gofile":
            url = "https://upload.gofile.io/uploadfile";
            if (s.gofileToken.trim()) fields.token = s.gofileToken.trim();
            break;
        case "tmpfiles": url = "https://tmpfiles.org/api/v1/upload"; break;
        case "tempsh": url = "https://temp.sh/upload"; break;
        case "0x0": url = "https://0x0.st"; break;
        case "pixeldrain":
        case "buzzheavier": {
            const file = typeof source === "string" ? await fileFromUrl(source) : source;
            const name = encodeURIComponent(file.name);
            const drain = service === "pixeldrain";
            url = (drain ? "https://pixeldrain.com/api/file/" : "https://w.buzzheavier.com/") + name;
            if (drain && s.pixelDrainKey.trim()) headers.Authorization = "Basic " + btoa(":" + s.pixelDrainKey.trim());
            const text = await sendUpload(url, { method: "PUT", headers, body: file.bytes });
            if (!drain && text.startsWith("https://")) return text;
            const result: { id?: string; code?: number; data?: { id?: string; }; } = JSON.parse(text);
            if (drain && result.id) return "https://pixeldrain.com/u/" + result.id;
            if (!drain && result.code === 201 && result.data?.id) return "https://buzzheavier.com/" + result.data.id;
            throw new Error("No file ID in upload response");
        }
        default: throw new Error("Unsupported uploader");
    }
    const file = typeof source === "string" ? await fileFromUrl(source) : source;
    const body = multipart(file, field, fields, headers);
    const text = await sendUpload(url, { method: "POST", headers, body });
    if (service === "catbox" || service === "litterbox" || service === "0x0" || service === "tempsh") return text;
    const result: {
        files?: { url: string; }[];
        fileURL?: string;
        success?: boolean;
        imageUrl?: string;
        rawUrl?: string;
        resource?: string;
        url?: string;
        status?: string;
        data?: { downloadPage?: string; code?: string; url?: string; };
    } = JSON.parse(text);
    switch (service) {
        case "zipline": return result.files?.[0]?.url ?? "";
        case "nest": return result.fileURL ?? "";
        case "ezhost": return result.success ? result.imageUrl || result.rawUrl || "" : "";
        case "gofile":
            if (result.status === "ok") return result.data?.downloadPage || (result.data?.code && "https://gofile.io/d/" + result.data.code) || "";
            break;
        case "tmpfiles":
            if (result.status === "success" && result.data?.url) return result.data.url.replace(/^https?:\/\/tmpfiles\.org\/(?!dl\/)/, "https://tmpfiles.org/dl/");
    }
    throw new Error("No file URL in upload response");
}

async function upload(source: UploadSource): Promise<string | null> {
    const session = generation;
    const channelId = SelectedChannelStore.getChannelId();
    if (typeof source === "string" && !/^https:\/\/\S+$/i.test(source)) {
        showToast?.("FileUpload: provide a valid https:// URL to upload.", "warning");
        return null;
    }
    if (!isAllowedUrlFileType(typeof source === "string" ? source : source.name)) {
        showToast?.("File type not allowed by current filter", "critical");
        return null;
    }

    const selected = String(settings.store.serviceType || "catbox");
    if (!supported.has(selected)) {
        showToast?.(getServiceLabel(selected) + " is not available in Phoenix yet.", "critical");
        return null;
    }
    if (typeof source !== "string") source = { ...source, name: uploadName(source.name) };
    const candidates = new Set([selected]);
    if (!settings.store.disableFallbacks && (selected === "catbox" || selected === "litterbox")) {
        for (const name of (settings.store.fallbackOrder || DEFAULT_FALLBACK_ORDER).split(/[\n,]/)) {
            const fallback = name.trim();
            if (fallback === "catbox" || fallback === "litterbox") candidates.add(fallback);
        }
    }

    let lastError = "unknown error";
    for (const svc of candidates) {
        let out: string;
        try {
            const result = await tryUploadViaService(svc, source);
            if (generation !== session) return null;
            const markdown = svc === "webdav" && settings.store.webdavShareType === "markdown" && result.startsWith("[");
            if (!markdown && (typeof result !== "string" || !/^https:\/\/\S+$/i.test(result) || !URL.parse(result))) {
                throw new Error("No valid HTTPS link returned");
            }
            out = markdown ? result : finalizeUrl(result);
        } catch (err) {
            if (generation !== session) return null;
            lastError = err instanceof Error ? err.message : "Request failed";
            continue;
        }
        if (settings.store.autoCopy) {
            try {
                copyToClipboard?.(out);
                showToast?.("Upload successful, URL copied to clipboard", "success");
            } catch {
                showToast?.("Upload successful, but failed to copy URL", "warning");
            }
        } else {
            showToast?.("Upload successful", "success");
        }
        if (settings.store.autoSend && channelId && channelId === SelectedChannelStore.getChannelId()) {
            insertTextIntoChatInputBox(settings.store.autoFormat ? `<${out}>` : out);
        }
        return out;
    }

    showToast?.(`FileUpload: upload failed (${lastError})`, "critical");
    return null;
}

const settings = definePluginSettings({
    serviceType: {
        type: OptionType.SELECT,
        description: "Selected uploader service",
        default: "catbox",
        options: SERVICE_OPTIONS,
        hidden: true,
    },
    serviceUrl: { type: OptionType.STRING, description: "Zipline service URL", default: "", hidden: true },
    ziplineToken: { type: OptionType.STRING, description: "Zipline auth token", default: "", hidden: true },
    ziplineStripExtension: { type: OptionType.BOOLEAN, description: "Strip file extension", default: false, hidden: true },
    ziplineOriginalName: { type: OptionType.BOOLEAN, description: "Keep original file name", default: false, hidden: true },
    folderId: { type: OptionType.STRING, description: "Optional Zipline folder ID", default: "", hidden: true },
    ezHostKey: { type: OptionType.STRING, description: "E-Z Host API key", default: "", hidden: true },
    nestToken: { type: OptionType.STRING, description: "Nest API token", default: "", hidden: true },
    encryptingHostKey: { type: OptionType.STRING, description: "Encrypting.host API key", default: "", hidden: true },
    encryptingHostUrlStyle: {
        type: OptionType.SELECT,
        description: "Encrypting.host URL style",
        default: "query",
        options: [
            { label: "Query", value: "query", default: true },
            { label: "Param", value: "param" },
            { label: "Fake Link", value: "fakelink" },
            { label: "Embed", value: "embed" },
        ],
        hidden: true,
    },
    encryptingHostDomains: { type: OptionType.STRING, description: "Encrypting.host domains JSON list", default: '["offensive"]', hidden: true },
    encryptingHostTitle: { type: OptionType.STRING, description: "Optional Encrypting.host embed title", default: "", hidden: true },
    encryptingHostColor: { type: OptionType.STRING, description: "Optional Encrypting.host embed color", default: "", hidden: true },
    encryptingHostFakelink: { type: OptionType.STRING, description: "Optional Encrypting.host fake link", default: "", hidden: true },
    s3Endpoint: { type: OptionType.STRING, description: "S3-compatible endpoint URL", default: "", hidden: true },
    s3Bucket: { type: OptionType.STRING, description: "S3 bucket name", default: "", hidden: true },
    s3Region: { type: OptionType.STRING, description: "S3 region (use auto for R2)", default: "auto", hidden: true },
    s3AccessKeyId: { type: OptionType.STRING, description: "S3 access key ID", default: "", hidden: true },
    s3SecretAccessKey: { type: OptionType.STRING, description: "S3 secret access key", default: "", hidden: true },
    s3SessionToken: { type: OptionType.STRING, description: "Optional S3 session token", default: "", hidden: true },
    s3PublicUrl: { type: OptionType.STRING, description: "Optional public base URL", default: "", hidden: true },
    s3Prefix: { type: OptionType.STRING, description: "Optional S3 object key prefix", default: "", hidden: true },
    s3ForcePathStyle: { type: OptionType.BOOLEAN, description: "Use path-style S3 URLs", default: true, hidden: true },
    litterboxExpiry: {
        type: OptionType.SELECT,
        description: "Litterbox retention window",
        default: "24h",
        options: [
            { label: "1 hour", value: "1h" },
            { label: "12 hours", value: "12h" },
            { label: "24 hours", value: "24h", default: true },
            { label: "72 hours", value: "72h" },
        ],
        hidden: true,
    },
    catboxUserhash: { type: OptionType.STRING, description: "Catbox userhash for account binding", default: "", hidden: true },
    sharexConfig: { type: OptionType.STRING, description: "ShareX custom uploader JSON", default: "", hidden: true },
    disableFallbacks: { type: OptionType.BOOLEAN, description: "Disable fallback upload services", default: false, hidden: true },
    autoSend: { type: OptionType.BOOLEAN, description: "Insert uploaded URL in chat input", default: false, hidden: true },
    autoFormat: { type: OptionType.BOOLEAN, description: "Wrap inserted URL in angle brackets", default: false, hidden: true },
    bypassDiscordUpload: { type: OptionType.BOOLEAN, description: "Bypass Discord uploads and use FileUpload instead.", default: true, hidden: true },
    bypassDiscordUploadOnlyOverLimit: { type: OptionType.BOOLEAN, description: "Only use FileUpload if the file(s) exceed the file size limit.", default: true, hidden: true },
    customDiscordFileSizeLimitMB: { type: OptionType.NUMBER, description: "Manual Discord file size limit in MB. 0 means automatic detection.", default: 0, hidden: true },
    gofileToken: { type: OptionType.STRING, description: "Optional GoFile API token", default: "", hidden: true },
    fallbackOrder: { type: OptionType.STRING, description: "Fallback uploader order", default: DEFAULT_FALLBACK_ORDER, hidden: true },
    pixelVaultKey: { type: OptionType.STRING, description: "PixelVault upload key", default: "", hidden: true },
    pixelDrainKey: { type: OptionType.STRING, description: "Optional PixelDrain API key", default: "", hidden: true },
    uploadTimeoutMs: { type: OptionType.NUMBER, description: "Upload timeout in milliseconds", default: 300000, hidden: true },
    stripQueryParams: { type: OptionType.BOOLEAN, description: "Strip query params from uploaded URLs", default: false, hidden: true },
    embedProxyEnabled: { type: OptionType.BOOLEAN, description: "Proxy uploaded video links through an embed helper service.", default: false, hidden: true },
    embedProxyService: {
        type: OptionType.SELECT,
        description: "Embed helper service to wrap uploaded video links.",
        default: "nfp",
        options: [
            { label: "CORS Proxy", value: "cors" },
            { label: "discord.nfp.is", value: "nfp", default: true },
        ],
        hidden: true,
    },
    corsProxyUrl: { type: OptionType.STRING, description: "Optional CORS proxy URL used for browser uploads", default: "", hidden: true },
    apngToGif: { type: OptionType.BOOLEAN, description: "Convert APNG uploads to GIF", default: false, hidden: true },
    preserveOriginalFilename: { type: OptionType.BOOLEAN, description: "Preserve the original filename when uploading.", default: true, hidden: true },
    autoCopy: { type: OptionType.BOOLEAN, description: "Auto copy upload URL", default: true, hidden: true },
    autoUploadPastedFiles: { hidden: true, type: OptionType.BOOLEAN, description: "Automatically upload files from clipboard to image host when pasting in chat input.", default: false },
    webdavUrl: { type: OptionType.STRING, description: "WebDAV server URL", default: "", hidden: true },
    webdavUsername: { type: OptionType.STRING, description: "WebDAV username", default: "", hidden: true },
    webdavPassword: { type: OptionType.STRING, description: "WebDAV password or app token", default: "", hidden: true },
    webdavDirectory: { type: OptionType.STRING, description: "Optional subdirectory on the WebDAV server", default: "", hidden: true },
    webdavServerType: {
        type: OptionType.SELECT,
        description: "WebDAV server type",
        default: "nextcloud",
        options: [
            { label: "Nextcloud", value: "nextcloud", default: true },
            { label: "ownCloud", value: "owncloud" },
            { label: "Generic WebDAV", value: "generic" },
        ],
        hidden: true,
    },
    webdavShareType: {
        type: OptionType.SELECT,
        description: "WebDAV share link format",
        default: "share-page",
        options: [
            { label: "Share Page", value: "share-page", default: true },
            { label: "Direct Download", value: "direct-download" },
            { label: "Markdown Link", value: "markdown" },
        ],
        hidden: true,
    },
    uploadAllowedFileTypes: { type: OptionType.STRING, description: "Comma-separated list of allowed file extensions (e.g. png,jpg,gif,mp4). Leave empty to allow all files.", default: "", hidden: true },
    settingsComponent: {
        type: OptionType.COMPONENT,
        description: "Settings",
        render(): Equicord.UiNode {
            const svc = String(settings.store.serviceType || "catbox");
            const serviceNodes: Equicord.UiNode[] = [];
            if (svc === "zipline") {
                serviceNodes.push(
                    { type: "input", id: "fu-url", value: String(settings.store.serviceUrl || ""), placeholder: "https://your-zipline-instance.com", action: "set-url" },
                    { type: "input", id: "fu-zipline-token", sensitive: true, value: String(settings.store.ziplineToken || ""), placeholder: "Zipline API token", action: "set-zipline-token" },
                    { type: "input", id: "fu-folder-id", value: String(settings.store.folderId || ""), placeholder: "Optional Zipline Folder ID", action: "set-folder-id" },
                    { type: "switch", id: "fu-zipline-strip", label: "Strip file extension", value: Boolean(settings.store.ziplineStripExtension), action: "toggle-zipline-strip" },
                    { type: "switch", id: "fu-zipline-orig", label: "Save original file name", value: Boolean(settings.store.ziplineOriginalName), action: "toggle-zipline-orig" },
                );
            } else if (svc === "ezhost") {
                serviceNodes.push(
                    { type: "input", id: "fu-ezhost-key", sensitive: true, value: String(settings.store.ezHostKey || ""), placeholder: "E-Z Host API key", action: "set-ezhost-key" },
                );
            } else if (svc === "nest") {
                serviceNodes.push(
                    { type: "input", id: "fu-nest-token", sensitive: true, value: String(settings.store.nestToken || ""), placeholder: "Nest API token", action: "set-nest-token" },
                );
            } else if (svc === "encryptinghost") {
                serviceNodes.push(
                    { type: "input", id: "fu-eh-key", sensitive: true, value: String(settings.store.encryptingHostKey || ""), placeholder: "Encrypting.host API key", action: "set-eh-key" },
                    {
                        type: "select",
                        id: "fu-eh-style",
                        value: String(settings.store.encryptingHostUrlStyle || "query"),
                        options: [
                            { label: "URL Style: Query", value: "query" },
                            { label: "URL Style: Param", value: "param" },
                            { label: "URL Style: Fake Link", value: "fakelink" },
                            { label: "URL Style: Embed", value: "embed" },
                        ],
                        action: "set-eh-style",
                    },
                    { type: "input", id: "fu-eh-domains", value: String(settings.store.encryptingHostDomains || '["offensive"]'), placeholder: '["offensive"]', action: "set-eh-domains" },
                    { type: "input", id: "fu-eh-title", value: String(settings.store.encryptingHostTitle || ""), placeholder: "Optional embed title", action: "set-eh-title" },
                    { type: "input", id: "fu-eh-color", value: String(settings.store.encryptingHostColor || ""), placeholder: "Optional embed color", action: "set-eh-color" },
                    { type: "input", id: "fu-eh-fakelink", value: String(settings.store.encryptingHostFakelink || ""), placeholder: "Optional fake link", action: "set-eh-fakelink" },
                );
            } else if (svc === "s3") {
                serviceNodes.push(
                    { type: "input", id: "fu-s3-endpoint", value: String(settings.store.s3Endpoint || ""), placeholder: "S3 Endpoint URL", action: "set-s3-endpoint" },
                    { type: "input", id: "fu-s3-bucket", value: String(settings.store.s3Bucket || ""), placeholder: "S3 Bucket", action: "set-s3-bucket" },
                    { type: "input", id: "fu-s3-region", value: String(settings.store.s3Region || "auto"), placeholder: "Region (auto for R2)", action: "set-s3-region" },
                    { type: "input", id: "fu-s3-ak", sensitive: true, value: String(settings.store.s3AccessKeyId || ""), placeholder: "S3 Access Key ID", action: "set-s3-ak" },
                    { type: "input", id: "fu-s3-sk", sensitive: true, value: String(settings.store.s3SecretAccessKey || ""), placeholder: "S3 Secret Access Key", action: "set-s3-sk" },
                    { type: "input", id: "fu-s3-st", sensitive: true, value: String(settings.store.s3SessionToken || ""), placeholder: "Optional S3 Session Token", action: "set-s3-st" },
                    { type: "input", id: "fu-s3-pub", value: String(settings.store.s3PublicUrl || ""), placeholder: "Optional Public Base URL", action: "set-s3-pub" },
                    { type: "input", id: "fu-s3-prefix", value: String(settings.store.s3Prefix || ""), placeholder: "Optional Object Key Prefix", action: "set-s3-prefix" },
                    { type: "switch", id: "fu-s3-pathstyle", label: "Use Path-Style Endpoint", value: Boolean(settings.store.s3ForcePathStyle), action: "toggle-s3-pathstyle" },
                );
            } else if (svc === "catbox") {
                serviceNodes.push(
                    { type: "input", id: "fu-catbox-hash", sensitive: true, value: String(settings.store.catboxUserhash || ""), placeholder: "Optional Catbox userhash", action: "set-catbox-hash" },
                );
            } else if (svc === "litterbox") {
                serviceNodes.push({
                    type: "select",
                    id: "fu-litterbox-expiry",
                    value: String(settings.store.litterboxExpiry || "24h"),
                    options: [
                        { label: "1 hour", value: "1h" },
                        { label: "12 hours", value: "12h" },
                        { label: "24 hours", value: "24h" },
                        { label: "72 hours", value: "72h" },
                    ],
                    action: "set-litterbox-expiry",
                });
            } else if (svc === "gofile") {
                serviceNodes.push(
                    { type: "input", id: "fu-gofile-token", sensitive: true, value: String(settings.store.gofileToken || ""), placeholder: "Optional GoFile API token", action: "set-gofile-token" },
                );
            } else if (svc === "pixelvault") {
                serviceNodes.push(
                    { type: "input", id: "fu-pv-key", sensitive: true, value: String(settings.store.pixelVaultKey || ""), placeholder: "PixelVault upload key", action: "set-pv-key" },
                );
            } else if (svc === "pixeldrain") {
                serviceNodes.push(
                    { type: "input", id: "fu-pd-key", sensitive: true, value: String(settings.store.pixelDrainKey || ""), placeholder: "Optional PixelDrain API key", action: "set-pd-key" },
                );
            } else if (svc === "sharex") {
                serviceNodes.push(
                    { type: "input", id: "fu-sharex-cfg", sensitive: true, value: String(settings.store.sharexConfig || ""), placeholder: '{"RequestMethod":"POST","RequestURL":"https://..."}', action: "set-sharex-cfg" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "fu-sharex-import", label: "Import .sxcu/.json", icon: "icons/Download.svg", variant: "secondary", size: "small", action: "import-sharex" },
                            { type: "button", id: "fu-sharex-validate", label: "Validate", icon: "icons/CheckmarkSmall.svg", variant: "secondary", size: "small", action: "validate-sharex" },
                        ],
                    },
                );
            } else if (svc === "webdav") {
                serviceNodes.push(
                    { type: "input", id: "fu-webdav-url", value: String(settings.store.webdavUrl || ""), placeholder: "WebDAV Server URL", action: "set-webdav-url" },
                    { type: "input", id: "fu-webdav-user", value: String(settings.store.webdavUsername || ""), placeholder: "WebDAV username", action: "set-webdav-user" },
                    { type: "input", id: "fu-webdav-pass", sensitive: true, value: String(settings.store.webdavPassword || ""), placeholder: "WebDAV password or app token", action: "set-webdav-pass" },
                    { type: "input", id: "fu-webdav-dir", value: String(settings.store.webdavDirectory || ""), placeholder: "Optional upload directory", action: "set-webdav-dir" },
                    {
                        type: "select",
                        id: "fu-webdav-type",
                        value: String(settings.store.webdavServerType || "nextcloud"),
                        options: [
                            { label: "Nextcloud", value: "nextcloud" },
                            { label: "ownCloud", value: "owncloud" },
                            { label: "Generic WebDAV", value: "generic" },
                        ],
                        action: "set-webdav-type",
                    },
                    ...(settings.store.webdavServerType !== "generic"
                        ? [{
                            type: "select" as const,
                            id: "fu-webdav-share",
                            value: String(settings.store.webdavShareType || "share-page"),
                            options: [
                                { label: "Share Page", value: "share-page" },
                                { label: "Direct Download", value: "direct-download" },
                                { label: "Markdown Link", value: "markdown" },
                            ],
                            action: "set-webdav-share",
                        }]
                        : []),
                );
            }

            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "select",
                        id: "fu-service",
                        value: svc,
                        options: SERVICE_OPTIONS.map(o => ({ label: o.label, value: o.value })),
                        action: "set-service",
                    },
                    { type: "button", id: "fu-choose-file", label: "Choose File to Upload to " + getServiceLabel(svc), action: "choose-file", disabled: !supported.has(svc) },
                    ...serviceNodes,
                    { type: "divider" },
                    { type: "switch", id: "fu-strip-query", label: "Strip Query Parameters", value: Boolean(settings.store.stripQueryParams), action: "toggle-strip-query" },
                    { type: "switch", id: "fu-embed-proxy", label: "Use Embed Proxy", value: Boolean(settings.store.embedProxyEnabled), action: "toggle-embed-proxy" },
                    ...(settings.store.embedProxyEnabled
                        ? [{
                            type: "select" as const,
                            id: "fu-embed-proxy-svc",
                            value: String(settings.store.embedProxyService || "nfp"),
                            options: [
                                { label: "CORS Proxy", value: "cors" },
                                { label: "discord.nfp.is", value: "nfp" },
                            ],
                            action: "set-embed-proxy-svc",
                        }]
                        : []),
                    { type: "switch", id: "fu-apng", label: "Convert APNG to GIF", value: Boolean(settings.store.apngToGif), action: "toggle-apng" },
                    { type: "switch", id: "fu-preserve-name", label: "Preserve Original Filename", value: Boolean(settings.store.preserveOriginalFilename), action: "toggle-preserve-name" },
                    { type: "switch", id: "fu-auto-copy", label: "Auto Copy URL", value: Boolean(settings.store.autoCopy), action: "toggle-auto-copy" },
                    { type: "switch", id: "fu-disable-fallbacks", label: "Disable Fallback Uploaders", value: Boolean(settings.store.disableFallbacks), action: "toggle-disable-fallbacks" },
                    { type: "switch", id: "fu-auto-send", label: "Insert URL into Chat Input", value: Boolean(settings.store.autoSend), action: "toggle-auto-send" },
                    { type: "switch", id: "fu-auto-format", label: "Format Inserted URL", value: Boolean(settings.store.autoFormat), action: "toggle-auto-format" },
                    { type: "divider" },
                    { type: "switch", id: "fu-bypass", label: "Bypass Discord Upload Button", value: Boolean(settings.store.bypassDiscordUpload), action: "toggle-bypass" },
                    { type: "switch", id: "fu-bypass-overlimit", label: "Respect Discord File Size Limit", value: Boolean(settings.store.bypassDiscordUploadOnlyOverLimit), action: "toggle-bypass-overlimit" },
                    { type: "input", id: "fu-limit-mb", value: settings.store.customDiscordFileSizeLimitMB > 0 ? String(settings.store.customDiscordFileSizeLimitMB) : "", placeholder: "Discord Limit Override (MB, empty = Auto)", action: "set-limit-mb" },
                    { type: "input", id: "fu-allowed-types", value: String(settings.store.uploadAllowedFileTypes || ""), placeholder: "Allowed File Types (e.g. png,jpg,gif,mp4)", action: "set-allowed-types" },
                    { type: "divider" },
                    { type: "input", id: "fu-cors-proxy", value: String(settings.store.corsProxyUrl || ""), placeholder: "Optional CORS Proxy URL", action: "set-cors-proxy" },
                    {
                        type: "select",
                        id: "fu-timeout",
                        value: String(settings.store.uploadTimeoutMs || 300000),
                        options: [
                            { label: "Timeout: 30 seconds", value: "30000" },
                            { label: "Timeout: 1 minute", value: "60000" },
                            { label: "Timeout: 2 minutes", value: "120000" },
                            { label: "Timeout: 5 minutes", value: "300000" },
                            { label: "Timeout: 10 minutes", value: "600000" },
                        ],
                        action: "set-timeout",
                    },
                    { type: "input", id: "fu-fallback-order", value: String(settings.store.fallbackOrder || DEFAULT_FALLBACK_ORDER), placeholder: "Fallback uploader order (comma-separated)", action: "set-fallback-order" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "fu-fallback-reset", label: "Reset Fallback Order", variant: "secondary", size: "small", action: "reset-fallback-order" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "choose-file") {
                void chooseFile();
            } else if (action === "set-service" && value) {
                settings.store.serviceType = value as any;
            } else if (action === "set-url" && typeof value === "string") settings.store.serviceUrl = value.trim();
            else if (action === "set-zipline-token" && typeof value === "string") settings.store.ziplineToken = value.trim();
            else if (action === "set-folder-id" && typeof value === "string") settings.store.folderId = value.trim();
            else if (action === "toggle-zipline-strip") settings.store.ziplineStripExtension = !settings.store.ziplineStripExtension;
            else if (action === "toggle-zipline-orig") settings.store.ziplineOriginalName = !settings.store.ziplineOriginalName;
            else if (action === "set-ezhost-key" && typeof value === "string") settings.store.ezHostKey = value.trim();
            else if (action === "set-nest-token" && typeof value === "string") settings.store.nestToken = value.trim();
            else if (action === "set-eh-key" && typeof value === "string") settings.store.encryptingHostKey = value.trim();
            else if (action === "set-eh-style" && value) settings.store.encryptingHostUrlStyle = value as any;
            else if (action === "set-eh-domains" && typeof value === "string") settings.store.encryptingHostDomains = value.trim();
            else if (action === "set-eh-title" && typeof value === "string") settings.store.encryptingHostTitle = value.trim();
            else if (action === "set-eh-color" && typeof value === "string") settings.store.encryptingHostColor = value.trim();
            else if (action === "set-eh-fakelink" && typeof value === "string") settings.store.encryptingHostFakelink = value.trim();
            else if (action === "set-s3-endpoint" && typeof value === "string") settings.store.s3Endpoint = value.trim();
            else if (action === "set-s3-bucket" && typeof value === "string") settings.store.s3Bucket = value.trim();
            else if (action === "set-s3-region" && typeof value === "string") settings.store.s3Region = value.trim() || "auto";
            else if (action === "set-s3-ak" && typeof value === "string") settings.store.s3AccessKeyId = value.trim();
            else if (action === "set-s3-sk" && typeof value === "string") settings.store.s3SecretAccessKey = value.trim();
            else if (action === "set-s3-st" && typeof value === "string") settings.store.s3SessionToken = value.trim();
            else if (action === "set-s3-pub" && typeof value === "string") settings.store.s3PublicUrl = value.trim();
            else if (action === "set-s3-prefix" && typeof value === "string") settings.store.s3Prefix = value.trim();
            else if (action === "toggle-s3-pathstyle") settings.store.s3ForcePathStyle = !settings.store.s3ForcePathStyle;
            else if (action === "set-catbox-hash" && typeof value === "string") settings.store.catboxUserhash = value.trim();
            else if (action === "set-litterbox-expiry" && value) settings.store.litterboxExpiry = value as any;
            else if (action === "set-gofile-token" && typeof value === "string") settings.store.gofileToken = value.trim();
            else if (action === "set-pv-key" && typeof value === "string") settings.store.pixelVaultKey = value.trim();
            else if (action === "set-pd-key" && typeof value === "string") settings.store.pixelDrainKey = value.trim();
            else if (action === "set-sharex-cfg" && typeof value === "string") settings.store.sharexConfig = value;
            else if (action === "validate-sharex") {
                try {
                    parseShareXConfig(settings.store.sharexConfig || "");
                    showToast?.("ShareX config is valid", "success");
                } catch (err) {
                    showToast?.(err instanceof Error ? err.message : "Invalid ShareX config", "critical");
                }
            } else if (action === "import-sharex") {
                void pickJson().then(raw => {
                    if (!raw) return;
                    try {
                        const parsed = parseShareXConfig(raw);
                        settings.store.sharexConfig = JSON.stringify(parsed, null, 2);
                        showToast?.("Imported ShareX config", "success");
                    } catch (err) {
                        showToast?.(err instanceof Error ? err.message : "Failed to import ShareX config", "critical");
                    }
                });
            } else if (action === "set-webdav-url" && typeof value === "string") settings.store.webdavUrl = value.trim();
            else if (action === "set-webdav-user" && typeof value === "string") settings.store.webdavUsername = value.trim();
            else if (action === "set-webdav-pass" && typeof value === "string") settings.store.webdavPassword = value.trim();
            else if (action === "set-webdav-dir" && typeof value === "string") settings.store.webdavDirectory = value.trim();
            else if (action === "set-webdav-type" && value) settings.store.webdavServerType = value as any;
            else if (action === "set-webdav-share" && value) settings.store.webdavShareType = value as any;
            else if (action === "toggle-strip-query") settings.store.stripQueryParams = !settings.store.stripQueryParams;
            else if (action === "toggle-embed-proxy") settings.store.embedProxyEnabled = !settings.store.embedProxyEnabled;
            else if (action === "set-embed-proxy-svc" && value) settings.store.embedProxyService = value as any;
            else if (action === "toggle-apng") settings.store.apngToGif = !settings.store.apngToGif;
            else if (action === "toggle-preserve-name") settings.store.preserveOriginalFilename = !settings.store.preserveOriginalFilename;
            else if (action === "toggle-auto-copy") settings.store.autoCopy = !settings.store.autoCopy;
            else if (action === "toggle-disable-fallbacks") settings.store.disableFallbacks = !settings.store.disableFallbacks;
            else if (action === "toggle-auto-send") settings.store.autoSend = !settings.store.autoSend;
            else if (action === "toggle-auto-format") settings.store.autoFormat = !settings.store.autoFormat;
            else if (action === "toggle-bypass") settings.store.bypassDiscordUpload = !settings.store.bypassDiscordUpload;
            else if (action === "toggle-bypass-overlimit") settings.store.bypassDiscordUploadOnlyOverLimit = !settings.store.bypassDiscordUploadOnlyOverLimit;
            else if (action === "set-limit-mb" && typeof value === "string") {
                const n = value.trim() === "" ? 0 : Number(value);
                if (Number.isFinite(n) && n >= 0) settings.store.customDiscordFileSizeLimitMB = n;
            } else if (action === "set-allowed-types" && typeof value === "string") settings.store.uploadAllowedFileTypes = value.trim();
            else if (action === "set-cors-proxy" && typeof value === "string") settings.store.corsProxyUrl = value.trim();
            else if (action === "set-timeout" && value) {
                const ms = Number(value);
                if (Number.isFinite(ms) && ms > 0) settings.store.uploadTimeoutMs = ms;
            } else if (action === "set-fallback-order" && typeof value === "string") settings.store.fallbackOrder = value.trim() || DEFAULT_FALLBACK_ORDER;
            else if (action === "reset-fallback-order") {
                settings.store.fallbackOrder = DEFAULT_FALLBACK_ORDER;
                showToast?.("Reset fallback order to default.", "info");
            }
        },
    },
});


async function handleContextUpload(event: Equicord.UiClickEvent, attachmentId?: string): Promise<void> {
    if (!attachmentId && event.value && /^https:\/\/\S+$/i.test(event.value.trim())) {
        await upload(event.value.trim());
        return;
    }
    const session = generation;
    const msg = await getContextMessage(event);
    if (generation !== session) return;
    const url = attachmentId
        ? msg?.attachments?.find((a: any) => String(a.id) === attachmentId)?.url
        : msg?.attachments?.[0]?.url
            ?? msg?.embeds?.[0]?.image?.url
            ?? msg?.embeds?.[0]?.video?.url
            ?? msg?.embeds?.[0]?.thumbnail?.url;
    if (typeof url === "string" && /^https:\/\/\S+$/i.test(url)) {
        await upload(url);
        return;
    }
    showToast?.("FileUpload: no media URL found in context.", "warning");
}

async function handleChatButtonClick(event: Equicord.UiClickEvent): Promise<void> {
    const channel = event.channelId ? ChannelStore.getChannel(event.channelId) : undefined;
    if (channel?.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return;
    await chooseFile();
}

async function chooseFile() {
    const session = generation;
    const service = settings.store.serviceType;
    const channel = SelectedChannelStore.getChannelId();
    try {
        const file = (await pickFiles({ accept: "*/*" }))?.[0];
        if (!file || generation !== session) return;
        if (service !== settings.store.serviceType || channel !== SelectedChannelStore.getChannelId()) {
            showToast?.("Channel or upload service changed. Choose the file again.", "warning");
            return;
        }
        await upload(file);
    } catch {
        if (generation === session) showToast?.("Could not open the selected file.", "critical");
    }
}

definePlugin({
    name: "FileUpload",
    description: "Upload files to hosting services like Zipline, Nest, and Catbox",
    tags: ["Media"],
    authors: [Devs.creations, EquicordDevs.keircn, Devs.ScattrdBlade],
    settings,

    toolboxActions: { "Upload to Host": chooseFile },

    stop() {
        generation++;
    },

    contextMenus: {
        "message": (children, { channelId, messageId, attachmentId }) => {
            const msg = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
            if (msg && !msg.attachments?.length && !msg.embeds?.length) return;
            const row = { id: "file-upload", label: `Upload to ${getServiceLabel()}`, onClick: (event: Equicord.UiClickEvent) => handleContextUpload(event, attachmentId) };
            const group = findGroupChildrenByChildId(["open-native-link", "copy-link"], children);
            if (group) group.push(row);
            else children.push([row]);
        },
        "image-context": (children, { attachmentId }) => {
            children.push([{ id: "file-upload", label: `Upload to ${getServiceLabel()}`, onClick: (event: Equicord.UiClickEvent) => handleContextUpload(event, attachmentId) }]);
        },
        "channel-attach": (children, { channelId }) => {
            const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
            if (channel?.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return;
            const row = { id: "file-upload-manual", label: "Upload to Host", onClick: handleChatButtonClick };
            const group = children[0];
            if (Array.isArray(group)) group.splice(1, 0, row);
            else children.push([row]);
        },
    },
});
