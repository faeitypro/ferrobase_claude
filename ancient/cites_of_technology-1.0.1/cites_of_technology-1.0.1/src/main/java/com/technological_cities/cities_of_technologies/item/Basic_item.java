package com.technological_cities.cities_of_technologies.item;

import com.technological_cities.cities_of_technologies.item.custom.metal_detector;
import com.technological_cities.cities_of_technologies.technological_cities;
import net.minecraft.world.item.Item;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.registries.DeferredRegister;
import net.minecraftforge.registries.ForgeRegistries;
import net.minecraftforge.registries.RegistryObject;

public class Basic_item {
    public static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, technological_cities.MODID);

    // One item
    public static final RegistryObject<Item> fps_item = ITEMS.register("fps", () -> new Item(new Item.Properties()));
    // End one item

    // Item stack
    public static final RegistryObject<Item> item_test = ITEMS.register("item_test", () -> new Item(new Item.Properties().stacksTo(1024)));
    public static final RegistryObject<Item> seconditem_test = ITEMS.register("seconditem_test", () -> new Item(new Item.Properties().stacksTo(12)));
    public static final RegistryObject<Item> tellurium_ingot = ITEMS.register("tellurium_ingot", () -> new Item(new Item.Properties()));
    public static final RegistryObject<Item> Raw_lead = ITEMS.register("raw_lead", () -> new Item(new Item.Properties()));
    public static final RegistryObject<Item> lead_Ingot = ITEMS.register("lead_ingot", () -> new Item(new Item.Properties()));
    public static final RegistryObject<Item> Raw_Lead_Plate = ITEMS.register("raw_lead_plate", () -> new Item(new Item.Properties()));
    public static final RegistryObject<Item> Reinforced_Lead_Plate = ITEMS.register("reinforced_lead_plate", () -> new Item(new Item.Properties()));
    public static final RegistryObject<Item> Armored_Lead_Safe = ITEMS.register("armored_lead_safe", () -> new metal_detector(new Item.Properties().durability(100).defaultDurability(0).setNoRepair()));

    // End item stack

    public static void register(IEventBus eventBus){
        ITEMS.register(eventBus);
    }

}
