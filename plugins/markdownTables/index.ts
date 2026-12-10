import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

type TableAlignment = "left" | "center" | "right" | null;

interface ParsedTable {
    header: string[];
    alignments: TableAlignment[];
    rows: string[][];
}

const SEPARATOR_CELL_RE = /^:?-{3,}:?$/;

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
    },
});

function isEscapedAt(value: string, index: number): boolean {
    let slashCount = 0;
    for (let i = index - 1; i >= 0 && value[i] === "\\"; i--) slashCount++;
    return slashCount % 2 === 1;
}

function hasUnescapedTableDelimiter(line: string): boolean {
    for (let i = 0; i < line.length; i++) {
        if (line[i] === "|" && !isEscapedAt(line, i)) return true;
    }
    return false;
}

function hasEscapedTableDelimiters(line: string): boolean {
    let count = 0;
    for (let i = 0; i < line.length; i++) {
        if (line[i] !== "|" || !isEscapedAt(line, i)) continue;
        if (++count >= 2) return true;
    }
    return false;
}

function hasTableDelimiter(line: string): boolean {
    return hasUnescapedTableDelimiter(line) || hasEscapedTableDelimiters(line);
}

function isIndentedCodeLine(line: string): boolean {
    return /^(?: {4,}|\t)/.test(line);
}

function isFenceLine(line: string): boolean {
    return /^(?: {0,3})(`{3,}|~{3,})/.test(line);
}

function canBeTableLine(line: string): boolean {
    return line.trim() !== ""
        && !isIndentedCodeLine(line)
        && !isFenceLine(line)
        && hasTableDelimiter(line);
}

function stripOuterPipes(line: string): string {
    const trimmed = line.trim();
    let start = 0;
    let end = trimmed.length;
    if (trimmed[start] === "|") start++;
    if (trimmed[end - 1] === "|" && !isEscapedAt(trimmed, end - 1)) end--;
    return trimmed.slice(start, end);
}

function hasOuterTablePipes(line: string): boolean {
    const trimmed = line.trim();
    return (trimmed.startsWith("|") || trimmed.startsWith("\\|"))
        && (trimmed.endsWith("|") || trimmed.endsWith("\\|"));
}

function splitTableRow(line: string): string[] {
    const cells: string[] = [];
    const row = stripOuterPipes(hasUnescapedTableDelimiter(line) ? line : line.replace(/\\\|/g, "|"));
    let current = "";
    for (let i = 0; i < row.length; i++) {
        const ch = row[i];
        if (ch === "\\" && row[i + 1] === "|" && !isEscapedAt(row, i)) {
            current += "|";
            i++;
            continue;
        }
        if (ch === "|" && !isEscapedAt(row, i)) {
            cells.push(current.trim());
            current = "";
            continue;
        }
        current += ch;
    }
    cells.push(current.trim());
    return cells;
}

function parseAlignment(cell: string): TableAlignment | undefined {
    const value = cell.trim();
    if (!SEPARATOR_CELL_RE.test(value)) return undefined;
    if (value.startsWith(":") && value.endsWith(":")) return "center";
    if (value.startsWith(":")) return "left";
    if (value.endsWith(":")) return "right";
    return null;
}

function parseSeparator(line: string): TableAlignment[] | null {
    if (!canBeTableLine(line)) return null;
    const cells = splitTableRow(line);
    if (cells.length < 2) return null;
    const alignments = cells.map(parseAlignment);
    if (alignments.some(a => a === undefined)) return null;
    return alignments as TableAlignment[];
}

function normaliseCells(cells: string[], width: number): string[] {
    return Array.from({ length: width }, (_, index) => cells[index] ?? "");
}

function isBlankLine(line: string): boolean {
    return line.trim() === "";
}

function nextContentLine(lines: string[], cursor: number, fenced: boolean[]): number {
    for (let i = cursor; i < lines.length; i++) {
        if (fenced[i]) return -1;
        if (!isBlankLine(lines[i])) return i;
    }
    return -1;
}

function canContinueTableAt(lines: string[], lineIndex: number, fenced: boolean[]): boolean {
    if (lineIndex < 0 || fenced[lineIndex]) return false;
    const line = lines[lineIndex];
    if (!canBeTableLine(line) || parseSeparator(line)) return false;
    return lineIndex >= lines.length - 1
        || fenced[lineIndex + 1]
        || !parseSeparator(lines[lineIndex + 1]);
}

function getFenceMask(lines: string[]): boolean[] {
    const mask = new Array<boolean>(lines.length).fill(false);
    let fenceChar: "`" | "~" | null = null;
    let fenceLength = 0;

    for (let i = 0; i < lines.length; i++) {
        const line = lines[i];
        const opening = /^(?: {0,3})(`{3,}|~{3,})/.exec(line);
        if (!fenceChar) {
            if (opening) {
                fenceChar = opening[1][0] as "`" | "~";
                fenceLength = opening[1].length;
                mask[i] = true;
            }
            continue;
        }
        mask[i] = true;
        const trimmed = line.trimStart();
        let closingLen = 0;
        while (trimmed[closingLen] === fenceChar) closingLen++;
        if (closingLen >= fenceLength && trimmed.slice(closingLen).trim() === "") {
            fenceChar = null;
            fenceLength = 0;
        }
    }
    return mask;
}

function parseTableAtLine(lines: string[], lineIndex: number, fenced: boolean[]): { table: ParsedTable; nextLineIndex: number } | null {
    if (lineIndex >= lines.length - 1) return null;
    if (fenced[lineIndex] || fenced[lineIndex + 1]) return null;
    if (!canBeTableLine(lines[lineIndex]) || !canBeTableLine(lines[lineIndex + 1])) return null;

    const headerCells = splitTableRow(lines[lineIndex]);
    if (headerCells.length < 2) return null;

    const alignments = parseSeparator(lines[lineIndex + 1]);
    if (!alignments) return null;

    const width = alignments.length;
    const rows: string[][] = [];
    let cursor = lineIndex + 2;

    while (cursor < lines.length && !fenced[cursor]) {
        const line = lines[cursor];
        if (canBeTableLine(line)) {
            rows.push(normaliseCells(splitTableRow(line), width));
            cursor++;
            continue;
        }
        if (rows.length > 0) {
            const nextIdx = nextContentLine(lines, cursor + 1, fenced);
            if (canContinueTableAt(lines, nextIdx, fenced)) {
                if (isBlankLine(line)) {
                    cursor = nextIdx;
                } else {
                    const lastRow = rows[rows.length - 1];
                    lastRow[width - 1] = `${lastRow[width - 1]} ${line.trim()}`.trim();
                    cursor++;
                }
                continue;
            }
        }
        break;
    }

    while (cursor > lineIndex + 2 && isBlankLine(lines[cursor - 1])) cursor--;
    if (rows.length === 0) return null;

    return {
        table: { header: normaliseCells(headerCells, width), alignments, rows },
        nextLineIndex: cursor,
    };
}

function parseLooseRowsAtLine(lines: string[], lineIndex: number, fenced: boolean[]): { table: ParsedTable; nextLineIndex: number } | null {
    if (fenced[lineIndex] || !canBeTableLine(lines[lineIndex]) || !hasOuterTablePipes(lines[lineIndex])) return null;
    const firstRow = splitTableRow(lines[lineIndex]);
    const width = firstRow.length;
    if (width < 3) return null;

    const rows: string[][] = [];
    let cursor = lineIndex;
    while (cursor < lines.length && !fenced[cursor] && canBeTableLine(lines[cursor]) && hasOuterTablePipes(lines[cursor])) {
        const cells = splitTableRow(lines[cursor]);
        if (cells.length < 3) break;
        rows.push(normaliseCells(cells, width));
        cursor++;
    }
    if (rows.length < 2) return null;

    return {
        table: { header: [], alignments: Array.from({ length: width }, () => null), rows },
        nextLineIndex: cursor,
    };
}

function formatAlignedTable(rows: string[][], alignments: TableAlignment[] = [], hasHeader = true): string {
    if (rows.length === 0) return "";
    const cols = Math.max(...rows.map(row => row.length));
    const widths = Array.from({ length: cols }, (_, index) =>
        Math.max(3, ...rows.map(row => (row[index] ?? "").length)));

    const formatRow = (row: string[]) => {
        const cells = widths.map((width, index) => {
            const cell = row[index] ?? "";
            const align = alignments[index] ?? null;
            if (align === "center") {
                const left = Math.floor((width - cell.length) / 2);
                return cell.padStart(cell.length + left).padEnd(width);
            }
            return align === "right" ? cell.padStart(width) : cell.padEnd(width);
        });
        return `| ${cells.join(" | ")} |`;
    };

    if (!hasHeader) return rows.map(formatRow).join("\n");
    const separator = `|-${widths.map(width => "-".repeat(width)).join("-|-")}-|`;
    return [formatRow(rows[0]), separator, ...rows.slice(1).map(formatRow)].join("\n");
}

function extractMarkdownTables(content: string): string {
    const lines = content.replace(/\r\n?/g, "\n").split("\n");
    const fenced = getFenceMask(lines);
    const tables: string[] = [];

    for (let i = 0; i < lines.length - 1; i++) {
        const parsed = parseTableAtLine(lines, i, fenced) ?? parseLooseRowsAtLine(lines, i, fenced);
        if (!parsed) continue;
        const { header, alignments, rows } = parsed.table;
        if (header.length > 0) {
            tables.push(formatAlignedTable([header, ...rows], alignments, true));
        } else {
            tables.push(formatAlignedTable(rows, alignments, false));
        }
        i = parsed.nextLineIndex - 1;
    }

    return tables.join("\n\n");
}

definePlugin({
    name: "MarkdownTables",
    description: "Render GitHub-style markdown tables in Discord messages.",
    tags: ["Chat", "Appearance"],
    authors: [{ name: "kiniyaku", id: "658209494609821699" }],
    settings,

    commands: [
        {
            name: "table",
            description: "Format a semicolon-separated pipe table into an aligned monospace block",
            usage: "/table ColA|ColB; val1|val2",
            execute(ctx) {
                const rows = ctx.rawArgs.split(";").map(splitTableRow).filter(row => row.some(Boolean));
                const formatted = formatAlignedTable(rows);
                if (!formatted) return { cancel: true };
                return { content: `\`\`\`\n${formatted}\n\`\`\`` };
            },
        },
    ],
});
