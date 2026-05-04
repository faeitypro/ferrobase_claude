package com.fight_the_beast.main;

import com.fight_the_beast.main.block.Basic_block;
import com.fight_the_beast.main.item.Basic_item;
import com.mojang.logging.LogUtils;
import net.minecraftforge.common.MinecraftForge;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.fml.common.Mod;
import net.minecraftforge.fml.event.lifecycle.FMLCommonSetupEvent;
import net.minecraftforge.fml.javafmlmod.FMLJavaModLoadingContext;
import org.slf4j.Logger;

// The value here should match an entry in the META-INF/mods.toml file
@Mod(fight_the_beast.MODID)
public class fight_the_beast
{
    // Define mod id in a common place for everything to reference
    public static final String MODID = "fight_the_beast";
    // Directly reference a slf4j logger
    private static final Logger LOGGER = LogUtils.getLogger();
    // Create a Deferred Register to hold Blocks which will all be registered under the "examplemod" namespace


    public fight_the_beast()
    {
        IEventBus modEventBus = FMLJavaModLoadingContext.get().getModEventBus();

        //le register de la creative tab
        //Creative_tabs.register(modEventBus);

        // Register the commonSetup method for modloading
        modEventBus.addListener(this::commonSetup);

        //ICI a mettre les chose a register
        Basic_block.register(modEventBus);
        Basic_item.register(modEventBus);


        // Register ourselves for server and other game events we are interested in
        MinecraftForge.EVENT_BUS.register(this);
    }

    private void commonSetup(final FMLCommonSetupEvent event)
    {

    }
}