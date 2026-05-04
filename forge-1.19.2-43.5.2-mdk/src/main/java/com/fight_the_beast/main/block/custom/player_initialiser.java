package com.fight_the_beast.main.block.custom;


import com.fight_the_beast.main.animation.AnimationController;
import com.fight_the_beast.main.client.ClientGUIInterraction;
import com.fight_the_beast.main.database.DatabaseManager;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.network.chat.Component;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraftforge.client.event.RenderPlayerEvent;

import java.util.List;
import java.util.concurrent.ThreadLocalRandom;


public class player_initialiser extends Block {




    public player_initialiser(Properties pProperties) {
        super(pProperties);
        //this.registerDefaultState(this.stateDefinition.any().setValue(POWERED, false));

    }

//    @Override
//    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
//        builder.add();
//    }
    public class AnimationState {
        public static boolean active = false;
        public static long endTime = 0;
    }

    @Override
    public InteractionResult use(BlockState state, Level level, BlockPos pos, Player player, InteractionHand hand, BlockHitResult hit) {

        if (!level.isClientSide) {
            String playerName = player.getName().getString();
            String uuidTag = player.getUUID().toString();
            AnimationState.active = true;
            AnimationState.endTime = System.currentTimeMillis() + 2000; // 2 sec



            if(!DatabaseManager.get_player_exists_by_uuid(uuidTag)) {
                DatabaseManager.player_add_at_first_login(uuidTag, playerName);
                player.sendSystemMessage(Component.literal("Player initialised."));
                //var test = player.serializeNBT();
                //player.sendSystemMessage(Component.literal(String.valueOf(test)));
            }
            else {player.sendSystemMessage(Component.literal("player already initialised"));
                //var test = player.serializeNBT();
                /*player.sendSystemMessage(Component.literal(String.valueOf(test)))*/;}

        }
        return InteractionResult.SUCCESS;

    }

}
