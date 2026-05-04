package com.fight_the_beast.main.client;

import com.fight_the_beast.main.animation.AnimationController;
import com.fight_the_beast.main.fight_the_beast;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.PlayerModel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraftforge.api.distmarker.Dist;
import net.minecraftforge.client.event.RenderPlayerEvent;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import net.minecraftforge.fml.common.Mod;
import net.minecraftforge.fml.event.lifecycle.FMLClientSetupEvent;

@Mod.EventBusSubscriber(
        modid = fight_the_beast.MODID,
        value = Dist.CLIENT/*,
        bus = Mod.EventBusSubscriber.Bus.MOD*/
)
public class ClientGUIInterraction {
    @SubscribeEvent
    public static void onRenderPlayer(RenderPlayerEvent.Pre event) {

        PlayerModel<AbstractClientPlayer> model = event.getRenderer().getModel();
        AbstractClientPlayer player = (AbstractClientPlayer) event.getEntity();

        float time = player.tickCount + event.getPartialTick();

        // ajoute ton animation
        model.rightArm.xRot += (float)Math.sin(time * 0.2F) * 0.2F;
        model.leftArm.xRot  += (float)Math.cos(time * 0.2F) * 0.2F;
    }
}
