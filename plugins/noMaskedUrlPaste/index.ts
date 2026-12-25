import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "NoMaskedUrlPaste",
    description: "Pasting a link while having text selected will not paste as masked URL",
    authors: [Devs.CatNoir],
    isVencord: true,
    tags: ["Chat", "Utility"],
});
