const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const UNITS = [["year", 31_536_000_000], ["month", 2_592_000_000], ["day", 86_400_000], ["hour", 3_600_000], ["minute", 60_000]] as const;

export function fromNow(ms: number) {
    const elapsed = Date.now() - ms;
    const [unit, size] = UNITS.find(([, length]) => elapsed >= length) ?? ["moment", 0];
    if (!size) return "just now";
    const count = Math.floor(elapsed / size);
    return `${count} ${unit}${count === 1 ? "" : "s"} ago`;
}

export function formatDay(ms: number) {
    const date = new Date(ms);
    return `${MONTHS[date.getMonth()]} ${date.getDate()}, ${date.getFullYear()}`;
}

export function formatDateTime(ms: number) {
    const date = new Date(ms);
    const pad = (value: number) => String(value).padStart(2, "0");
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
