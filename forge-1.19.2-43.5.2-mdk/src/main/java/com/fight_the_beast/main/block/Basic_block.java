package com.fight_the_beast.main.block;

import com.fight_the_beast.main.block.custom.mana_detector;
import com.fight_the_beast.main.Item.Basic_item;
import com.fight_the_beast.main.block.custom.player_initialiser;
import com.fight_the_beast.main.fight_the_beast;
import net.minecraft.util.valueproviders.UniformInt;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.DropExperienceBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.registries.DeferredRegister;
import net.minecraftforge.registries.ForgeRegistries;
import net.minecraftforge.registries.RegistryObject;

import java.util.function.Supplier;

public class Basic_block {
    public static final DeferredRegister<Block> BLOCKS =
            DeferredRegister.create(ForgeRegistries.BLOCKS, fight_the_beast.MODID);

    // One block
    public static final RegistryObject<Block> MANA_DETECTOR = registriesBlock("mana_detector",
            () -> new mana_detector(BlockBehaviour.Properties.copy(Blocks.BARRIER).noLootTable()));
    // End one block

    // Block stack
    public static final RegistryObject<Block> PLAYER_initialiser = registriesBlock("player_initialiser",
            () -> new player_initialiser(BlockBehaviour.Properties.copy(Blocks.BEDROCK)));
    // End block stack



    private static <T extends Block> RegistryObject<T> registriesBlock(String name, Supplier<T> block) {
        RegistryObject<T> toReturn = BLOCKS.register(name, block);
        registerBlockItem(name, toReturn);
        return toReturn;
    }

    private static <T extends Block> RegistryObject<Item> registerBlockItem(String name, RegistryObject<T> block) {
        return Basic_item.ITEMS.register(name, () -> new BlockItem(block.get(), new Item.Properties()));
    }

    public static void register(IEventBus eventBus) {
        BLOCKS.register(eventBus);
    }

}
