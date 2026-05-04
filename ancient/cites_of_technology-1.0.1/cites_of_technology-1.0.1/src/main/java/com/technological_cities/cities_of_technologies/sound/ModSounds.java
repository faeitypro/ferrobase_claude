package com.technological_cities.cities_of_technologies.sound;

import com.technological_cities.cities_of_technologies.technological_cities;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.sounds.SoundEvent;
import net.minecraftforge.common.util.ForgeSoundType;
import net.minecraftforge.eventbus.api.IEventBus;
import net.minecraftforge.registries.DeferredRegister;
import net.minecraftforge.registries.ForgeRegistries;
import net.minecraftforge.registries.RegistryObject;
import net.minecraftforge.fml.javafmlmod.FMLJavaModLoadingContext;

public class ModSounds {
    public static final DeferredRegister<SoundEvent> SOUNDS_EVENTS =
            DeferredRegister.create(ForgeRegistries.SOUND_EVENTS, technological_cities.MODID);

    // One sound
    public static final RegistryObject<SoundEvent> ALARM_DETECTOR = registerSoundEvents("alarm_detector");
    // End one sound

    // Stack of sound
    public static final RegistryObject<SoundEvent> ALARM_DETECTOR_PLACE = registerSoundEvents("alarm_detector_place");
    // End stack of sound

    /*
    * public static final ForgeSoundType SOUND_BLOCK_sounds = new ForgeSoundType(1f, 1f,
    *        ModSounds.ALARM_DETECTOR_PLACE);
    */

    private static RegistryObject<SoundEvent> registerSoundEvents(String name) {
        return SOUNDS_EVENTS.register(name, () -> SoundEvent.createVariableRangeEvent(new ResourceLocation(technological_cities.MODID, name)));
    }
    public static void register(IEventBus eventBus) {
        SOUNDS_EVENTS.register(eventBus);
    }
}
