import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "DirectFileDownload",
    description: "Directly download files from Discord instead of opening them in the browser",
    authors: [Devs.imnotplayinginreallife],
});
