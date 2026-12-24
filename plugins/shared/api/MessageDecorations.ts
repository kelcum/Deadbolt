const decorations = equicord.ui.messageDecorations;

export function addMessageDecoration(id: string, render: Equicord.MessageDecorationFactory, onAction?: Equicord.UiSlotMeta["onAction"]): void;
export function addMessageDecoration(id: string, meta?: Equicord.UiSlotMeta, target?: string): () => void;
export function addMessageDecoration(id: string, render?: Equicord.MessageDecorationFactory | Equicord.UiSlotMeta, extra?: string | Equicord.UiSlotMeta["onAction"]) {
    return typeof render === "function" ? decorations.addMessageDecoration(id, render, extra as Equicord.UiSlotMeta["onAction"]) : decorations.add(id, render, extra as string);
}
export const updateMessageDecoration = decorations.update.bind(decorations);
export const removeMessageDecoration = decorations.removeMessageDecoration.bind(decorations);
export const refreshMessageDecorations = decorations.refresh.bind(decorations);
export const listMessageDecorations = decorations.list.bind(decorations);
export const openMessageDecorationMenu = decorations.openMenu.bind(decorations);
