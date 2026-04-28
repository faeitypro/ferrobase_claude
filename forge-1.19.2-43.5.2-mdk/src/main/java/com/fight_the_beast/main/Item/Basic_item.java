package com.fight_the_beast.main.Item;

import com.fight_the_beast.main.fight_the_beast;
import net.minecraft.world.item.Item;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.registries.DeferredRegister;
import net.minecraftforge.registries.ForgeRegistries;
import net.minecraftforge.registries.RegistryObject;

public class Basic_item {
    public static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, fight_the_beast.MODID);

    // One item
    public static final RegistryObject<Item> Item_Test = ITEMS.register("item_test", () -> new Item(new Item.Properties()));
    // End one item

    // Item stack

    // End item stack

    public static void register(IEventBus eventBus){
        ITEMS.register(eventBus);
    }
}