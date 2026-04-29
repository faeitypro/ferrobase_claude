package com.fight_the_beast.main.animation;

import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.model.PlayerModel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.renderer.MultiBufferSource;
import net.minecraft.client.renderer.entity.EntityRendererProvider;
import net.minecraft.client.renderer.entity.player.PlayerRenderer;
import org.jetbrains.annotations.NotNull;


public class AnimationController extends PlayerRenderer {
    public AnimationController(EntityRendererProvider.Context ctx, boolean slim) {
        super(ctx, slim);
    }



    @Override
    public void render(AbstractClientPlayer player, float yaw, float partialTicks,
                       @NotNull PoseStack poseStack, @NotNull MultiBufferSource buffer, int light) {

        super.render(player, yaw, partialTicks, poseStack, buffer, light);

        PlayerModel<AbstractClientPlayer> model = this.getModel();

        // animation custom
        float time = player.tickCount + partialTicks;

        model.rightArm.xRot = (float)Math.sin(time * 0.2F) * 0.5F;
        model.leftArm.xRot  = (float)Math.cos(time * 0.2F) * 0.5F;

        super.render(player, yaw, partialTicks, poseStack, buffer, light);
    }

}
