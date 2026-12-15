import { Devs } from "../shared/constants";

const { definePlugin, migratePluginSettings } = equicord;

migratePluginSettings("PetPet", "petpet");

definePlugin({
    name: "PetPet",
    description: "Adds a /petpet slash command to create headpet gifs from any image",
    tags: ["Fun", "Commands"],
    authors: [Devs.Ven, Devs.u32],
});
