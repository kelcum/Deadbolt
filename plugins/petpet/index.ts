const { definePlugin, migratePluginSettings } = equicord;

migratePluginSettings("PetPet", "petpet");

definePlugin({
    name: "PetPet",
    description: "Adds a /petpet slash command to create headpet gifs from any image",
    tags: ["Fun", "Commands"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "u32", id: "1063237286818488351" },
    ],
});
