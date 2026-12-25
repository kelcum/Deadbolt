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

type UploadSource = string | { name: string; bytes: Uint8Array };

const SUPPORTED_SERVICES = new Set([
    "catbox", "litterbox", "0x0", "tmpfiles", "tempsh", "gofile",
    "zipline", "nest", "ezhost", "encryptinghost", "pixelvault", "pixeldrain", "buzzheavier", "filebin", "sharex", "webdav",
]);

function buildMultipart(
    fields: Record<string, string>,
    fileField: string,
    filename: string,
    bytes: Uint8Array,
): { body: Uint8Array; contentType: string; } {
    const boundary = `----Equicord${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`;
    const encoder = new TextEncoder();
    const safeName = filename.replace(/["\r\n]/g, "_");
    let header = "";
    for (const [key, value] of Object.entries(fields)) {
        header += `--${boundary}\r\nContent-Disposition: form-data; name="${key}"\r\n\r\n${value}\r\n`;
    }
    const prefix = encoder.encode(
        header + `--${boundary}\r\nContent-Disposition: form-data; name="${fileField}"; filename="${safeName}"\r\nContent-Type: application/octet-stream\r\n\r\n`,
    );
    const suffix = encoder.encode(`\r\n--${boundary}--\r\n`);
    const body = new Uint8Array(prefix.length + bytes.length + suffix.length);
    body.set(prefix);
    body.set(bytes, prefix.length);
    body.set(suffix, prefix.length + bytes.length);
    return { body, contentType: `multipart/form-data; boundary=${boundary}` };
}

async function resolveFileBytes(source: UploadSource): Promise<{ name: string; bytes: Uint8Array; }> {
    if (typeof source !== "string") {
        const name = settings.store.preserveOriginalFilename
            ? source.name
            : `upload.${getUrlExtension(source.name) ?? "bin"}`;
        return { name, bytes: source.bytes };
    }
    const res = await fetch(source);
    if (!res.ok) throw new Error(`Failed to fetch source file (HTTP ${res.status})`);
    const bytes = await res.bytes();
    const rawName = URL.parse(source)?.pathname.split("/").pop() || "upload.bin";
    const name = settings.store.preserveOriginalFilename
        ? rawName
        : `upload.${getUrlExtension(rawName) ?? "bin"}`;
    return { name, bytes };
}

async function tryUploadViaService(service: string, source: UploadSource): Promise<string> {
    if (service === "sharex") {
        const cfg = parseShareXConfig(settings.store.sharexConfig || "");
        const bodyType = (cfg.Body || "MultipartFormData").toLowerCase();
        const method = (cfg.RequestMethod || "POST").toUpperCase() as Equicord.FetchInit["method"];
        if (bodyType === "json" && typeof source === "string") {
            const filename = URL.parse(source)?.pathname.split("/").pop() || "upload";
            const resolveVal = (v: string | number | boolean) =>
                String(v).replace(/\$filename\$|\{filename\}/g, filename).replace(/\$input\$|\{input\}/g, source);
            const headers: Record<string, string> = { "Content-Type": "application/json" };
            for (const [k, v] of Object.entries(cfg.Headers || {})) headers[k] = resolveVal(v);
            const payload: Record<string, string> = {};
            for (const [k, v] of Object.entries(cfg.Arguments || {})) payload[k] = resolveVal(v);
            const res = await fetch(toProxiedUrl(cfg.RequestURL!.trim()), { method, headers, body: JSON.stringify(payload) });
            const text = await res.text();
            let json: unknown = null;
            try { json = text ? JSON.parse(text) : null; } catch {}
            if (!res.ok) throw new Error(resolveShareXTemplate(cfg.ErrorMessage, text, json) || `HTTP ${res.status}`);
            const resolved = resolveShareXTemplate(cfg.URL, text, json)?.trim()
                || (json && typeof json === "object" && "url" in json ? String((json as any).url || "") : text.trim());
            if (!resolved) throw new Error("No URL returned from ShareX uploader");
            return resolved;
        }
        const file = await resolveFileBytes(source);
        const fields: Record<string, string> = {};
        for (const [k, v] of Object.entries(cfg.Arguments || {})) fields[k] = String(v);
        const { body, contentType } = buildMultipart(fields, cfg.FileFormName || "file", file.name, file.bytes);
        const headers: Record<string, string> = { "Content-Type": contentType };
        for (const [k, v] of Object.entries(cfg.Headers || {})) headers[k] = String(v);
        const res = await fetch(toProxiedUrl(cfg.RequestURL!.trim()), { method, headers, body });
        const text = await res.text();
        let json: unknown = null;
        try { json = text ? JSON.parse(text) : null; } catch {}
        if (!res.ok) throw new Error(resolveShareXTemplate(cfg.ErrorMessage, text, json) || `HTTP ${res.status}`);
        const resolved = resolveShareXTemplate(cfg.URL, text, json)?.trim()
            || (json && typeof json === "object" && "url" in json ? String((json as any).url || "") : text.trim());
        if (!resolved) throw new Error("No URL returned from ShareX uploader");
        return resolved;
    }

    if (service === "catbox" || service === "litterbox") {
        const useLitterbox = service === "litterbox";
        const endpoint = useLitterbox
            ? "https://litterbox.catbox.moe/resources/internals/api.php"
            : "https://catbox.moe/user/api.php";
        const fields: Record<string, string> = {};
        if (useLitterbox) fields.time = String(settings.store.litterboxExpiry || "24h");
        else if (settings.store.catboxUserhash) fields.userhash = settings.store.catboxUserhash;

        let body: string | Uint8Array;
        let contentType: string;
        if (typeof source === "string") {
            const params = new URLSearchParams({ ...fields, reqtype: "urlupload", url: source });
            contentType = "application/x-www-form-urlencoded";
            body = params.toString();
        } else {
            const file = await resolveFileBytes(source);
            ({ body, contentType } = buildMultipart({ ...fields, reqtype: "fileupload" }, "fileToUpload", file.name, file.bytes));
        }
        const res = await fetch(toProxiedUrl(endpoint), { method: "POST", headers: { "Content-Type": contentType }, body });
        const cleaned = (await res.text()).trim();
        if (!res.ok || !cleaned.startsWith("https://")) {
            throw new Error(cleaned.slice(0, 80) || `HTTP ${res.status}`);
        }
        return cleaned;
    }

    if (service === "0x0" || service === "tempsh") {
        const file = await resolveFileBytes(source);
        const endpoint = service === "0x0" ? "https://0x0.st" : "https://temp.sh/upload";
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const res = await fetch(toProxiedUrl(endpoint), { method: "POST", headers: { "Content-Type": contentType }, body });
        const cleaned = (await res.text()).trim();
        if (!res.ok || !/^https?:\/\//i.test(cleaned)) throw new Error(cleaned.slice(0, 80) || `HTTP ${res.status}`);
        return cleaned;
    }

    if (service === "tmpfiles") {
        const file = await resolveFileBytes(source);
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const res = await fetch(toProxiedUrl("https://tmpfiles.org/api/v1/upload"), {
            method: "POST",
            headers: { "Content-Type": contentType },
            body,
        });
        const data = await res.json<any>().catch(() => null);
        const url = data?.data?.url;
        if (!res.ok || typeof url !== "string") throw new Error(data?.message || `HTTP ${res.status}`);
        return url.replace(/^http:\/\//i, "https://");
    }

    if (service === "gofile") {
        const file = await resolveFileBytes(source);
        const srvRes = await fetch("https://api.gofile.io/servers");
        const srvJson = await srvRes.json<any>().catch(() => null);
        const server = srvJson?.data?.servers?.[0]?.name || "store1";
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const headers: Record<string, string> = { "Content-Type": contentType };
        if (settings.store.gofileToken) headers.Authorization = `Bearer ${settings.store.gofileToken}`;
        const res = await fetch(toProxiedUrl(`https://${server}.gofile.io/contents/uploadfile`), { method: "POST", headers, body });
        const data = await res.json<any>().catch(() => null);
        const url = data?.data?.downloadPage;
        if (!res.ok || typeof url !== "string") throw new Error(data?.status || `HTTP ${res.status}`);
        return url;
    }

    if (service === "zipline") {
        const base = (settings.store.serviceUrl || "").trim().replace(/\/+$/, "");
        const token = (settings.store.ziplineToken || "").trim();
        if (!base || !token) throw new Error("Zipline URL and auth token are required");
        const file = await resolveFileBytes(source);
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const headers: Record<string, string> = { "Content-Type": contentType, Authorization: token };
        if (settings.store.folderId) headers["x-zipline-folder"] = settings.store.folderId;
        if (settings.store.ziplineOriginalName) headers["x-zipline-original-name"] = "true";
        const res = await fetch(toProxiedUrl(`${base}/api/upload`), { method: "POST", headers, body });
        const data = await res.json<any>().catch(() => null);
        const first = Array.isArray(data?.files) ? data.files[0] : undefined;
        let url = typeof first === "string" ? first : first?.url;
        if (!res.ok || typeof url !== "string") throw new Error(data?.error || `HTTP ${res.status}`);
        if (settings.store.ziplineStripExtension) url = url.replace(/\.[a-z0-9]{1,8}$/i, "");
        return url;
    }

    if (service === "nest") {
        const token = (settings.store.nestToken || "").trim();
        if (!token) throw new Error("Nest API token is required");
        const file = await resolveFileBytes(source);
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const res = await fetch(toProxiedUrl("https://nest.rip/api/files/upload"), {
            method: "POST",
            headers: { "Content-Type": contentType, Authorization: token },
            body,
        });
        const data = await res.json<any>().catch(() => null);
        const url = data?.fileURL || data?.url;
        if (!res.ok || typeof url !== "string") throw new Error(data?.message || `HTTP ${res.status}`);
        return url;
    }

    if (service === "ezhost") {
        const key = (settings.store.ezHostKey || "").trim();
        if (!key) throw new Error("E-Z Host API key is required");
        const file = await resolveFileBytes(source);
        const { body, contentType } = buildMultipart({}, "file", file.name, file.bytes);
        const res = await fetch(toProxiedUrl("https://api.e-z.host/files"), {
            method: "POST",
            headers: { "Content-Type": contentType, key },
            body,
        });
        const data = await res.json<any>().catch(() => null);
        const url = data?.imageUrl || data?.url;
        if (!res.ok || typeof url !== "string") throw new Error(data?.error || `HTTP ${res.status}`);
        return url;
    }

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
        const file = await resolveFileBytes(source);
        const { body, contentType } = buildMultipart(fields, "file", file.name, file.bytes);
        const res = await fetch(vault ? "https://pixelvault.co/" : "https://encrypting.host/upload", {
            method: "POST",
            headers: { ...headers, "Content-Type": contentType },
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
        const file = await resolveFileBytes(source);
        const name = typeof source === "string" ? decodeURIComponent(file.name) : file.name;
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

    if (service === "pixeldrain") {
        const file = await resolveFileBytes(source);
        const headers: Record<string, string> = {};
        if (settings.store.pixelDrainKey) headers.Authorization = `Basic ${btoa(`:${settings.store.pixelDrainKey}`)}`;
        const res = await fetch(toProxiedUrl(`https://pixeldrain.com/api/file/${encodeURIComponent(file.name)}`), {
            method: "PUT",
            headers,
            body: file.bytes,
        });
        const data = await res.json<any>().catch(() => null);
        if (!res.ok || !data?.id) throw new Error(data?.message || `HTTP ${res.status}`);
        return `https://pixeldrain.com/u/${data.id}`;
    }

    if (service === "buzzheavier") {
        const file = await resolveFileBytes(source);
        const res = await fetch(toProxiedUrl(`https://w.buzzheavier.com/${encodeURIComponent(file.name)}`), {
            method: "PUT",
            body: file.bytes,
        });
        const data = await res.json<any>().catch(() => null);
        const id = data?.data?.id || data?.id;
        if (!res.ok || !id) throw new Error(data?.message || `HTTP ${res.status}`);
        return `https://buzzheavier.com/${id}`;
    }

    if (service === "filebin") {
        const file = await resolveFileBytes(source);
        const bin = `eq${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
        const url = `https://filebin.net/${bin}/${encodeURIComponent(file.name)}`;
        const res = await fetch(toProxiedUrl(url), { method: "POST", body: file.bytes });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        return url;
    }

    throw new Error(`${getServiceLabel(service)} is not implemented`);
}

async function upload(source: UploadSource): Promise<string | null> {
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
    const isImplemented = SUPPORTED_SERVICES.has(selected);

    const candidates: string[] = [];
    if (isImplemented) {
        candidates.push(selected);
    }
    if (!settings.store.disableFallbacks && selected !== "sharex" && selected !== "webdav") {
        const order = (settings.store.fallbackOrder || DEFAULT_FALLBACK_ORDER)
            .split(/[\n,]/)
            .map(s => s.trim())
            .filter(s => SUPPORTED_SERVICES.has(s) && s !== "sharex" && s !== "webdav");
        for (const svc of order) {
            if (!candidates.includes(svc)) candidates.push(svc);
        }
    }

    if (candidates.length === 0) {
        showToast?.(
            `FileUpload: ${getServiceLabel(selected)} is not implemented yet. Choose another host in FileUpload settings.`,
            "critical",
        );
        return null;
    }

    let lastError = "unknown error";
    for (const svc of candidates) {
        let out: string;
        try {
            out = finalizeUrl(await tryUploadViaService(svc, source));
        } catch (err) {
            lastError = err instanceof Error ? err.message : String(err);
            continue;
        }
        if (settings.store.autoCopy) {
            try {
                if (!copyToClipboard?.(out)) throw new Error("Clipboard unavailable");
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
    autoUploadPastedFiles: { type: OptionType.BOOLEAN, description: "Automatically upload files from clipboard to image host when pasting in chat input.", default: false },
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
                    { type: "input", id: "fu-zipline-token", value: String(settings.store.ziplineToken || ""), placeholder: "Zipline API token", action: "set-zipline-token" },
                    { type: "input", id: "fu-folder-id", value: String(settings.store.folderId || ""), placeholder: "Optional Zipline Folder ID", action: "set-folder-id" },
                    { type: "switch", id: "fu-zipline-strip", label: "Strip file extension", value: Boolean(settings.store.ziplineStripExtension), action: "toggle-zipline-strip" },
                    { type: "switch", id: "fu-zipline-orig", label: "Save original file name", value: Boolean(settings.store.ziplineOriginalName), action: "toggle-zipline-orig" },
                );
            } else if (svc === "ezhost") {
                serviceNodes.push(
                    { type: "input", id: "fu-ezhost-key", value: String(settings.store.ezHostKey || ""), placeholder: "E-Z Host API key", action: "set-ezhost-key" },
                );
            } else if (svc === "nest") {
                serviceNodes.push(
                    { type: "input", id: "fu-nest-token", value: String(settings.store.nestToken || ""), placeholder: "Nest API token", action: "set-nest-token" },
                );
            } else if (svc === "encryptinghost") {
                serviceNodes.push(
                    { type: "input", id: "fu-eh-key", value: String(settings.store.encryptingHostKey || ""), placeholder: "Encrypting.host API key", action: "set-eh-key" },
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
                    { type: "input", id: "fu-s3-ak", value: String(settings.store.s3AccessKeyId || ""), placeholder: "S3 Access Key ID", action: "set-s3-ak" },
                    { type: "input", id: "fu-s3-sk", value: String(settings.store.s3SecretAccessKey || ""), placeholder: "S3 Secret Access Key", action: "set-s3-sk" },
                    { type: "input", id: "fu-s3-st", value: String(settings.store.s3SessionToken || ""), placeholder: "Optional S3 Session Token", action: "set-s3-st" },
                    { type: "input", id: "fu-s3-pub", value: String(settings.store.s3PublicUrl || ""), placeholder: "Optional Public Base URL", action: "set-s3-pub" },
                    { type: "input", id: "fu-s3-prefix", value: String(settings.store.s3Prefix || ""), placeholder: "Optional Object Key Prefix", action: "set-s3-prefix" },
                    { type: "switch", id: "fu-s3-pathstyle", label: "Use Path-Style Endpoint", value: Boolean(settings.store.s3ForcePathStyle), action: "toggle-s3-pathstyle" },
                );
            } else if (svc === "catbox") {
                serviceNodes.push(
                    { type: "input", id: "fu-catbox-hash", value: String(settings.store.catboxUserhash || ""), placeholder: "Optional Catbox userhash", action: "set-catbox-hash" },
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
                    { type: "input", id: "fu-gofile-token", value: String(settings.store.gofileToken || ""), placeholder: "Optional GoFile API token", action: "set-gofile-token" },
                );
            } else if (svc === "pixelvault") {
                serviceNodes.push(
                    { type: "input", id: "fu-pv-key", value: String(settings.store.pixelVaultKey || ""), placeholder: "PixelVault upload key", action: "set-pv-key" },
                );
            } else if (svc === "pixeldrain") {
                serviceNodes.push(
                    { type: "input", id: "fu-pd-key", value: String(settings.store.pixelDrainKey || ""), placeholder: "Optional PixelDrain API key", action: "set-pd-key" },
                );
            } else if (svc === "sharex") {
                serviceNodes.push(
                    { type: "input", id: "fu-sharex-cfg", value: String(settings.store.sharexConfig || ""), placeholder: '{"RequestMethod":"POST","RequestURL":"https://..."}', action: "set-sharex-cfg" },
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
                    { type: "input", id: "fu-webdav-pass", value: String(settings.store.webdavPassword || ""), placeholder: "WebDAV password or app token", action: "set-webdav-pass" },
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
            if (action === "set-service" && value) {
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
    const msg = await getContextMessage(event);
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
    const file = (await pickFiles({ accept: "*/*" }))?.[0];
    if (file) await upload(file);
}

definePlugin({
    name: "FileUpload",
    description: "Upload files to hosting services like Zipline, Nest, S3, and WebDAV",
    tags: ["Media"],
    authors: [Devs.creations, EquicordDevs.keircn, Devs.ScattrdBlade],
    settings,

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
