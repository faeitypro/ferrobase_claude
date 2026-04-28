package com.fight_the_beast.main.block.custom;


import com.fight_the_beast.main.database.DatabaseManager;
import net.minecraft.core.BlockPos;
import net.minecraft.network.chat.Component;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;

import java.util.List;
import java.util.concurrent.ThreadLocalRandom;


public class mana_detector extends Block {




    public mana_detector(Properties pProperties) {
        super(pProperties);
        //this.registerDefaultState(this.stateDefinition.any().setValue(POWERED, false));

    }

//    @Override
//    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
//        builder.add();
//    }

    @Override
    public InteractionResult use(BlockState state, Level level, BlockPos pos, Player player, InteractionHand hand, BlockHitResult hit) {

        if (!level.isClientSide) {
            String playerName = player.getName().getString();
            String uuidTag = player.getUUID().toString();

            if (DatabaseManager.get_player_classes_by_player_uuid_boolean(uuidTag)==false)
            {
                List<String> classes = DatabaseManager.get_all_classes_by_rarities("common");
                int index = ThreadLocalRandom.current().nextInt(classes.size());
                String classChoosed = classes.get(index);

                DatabaseManager.update_player_class_by_ftbuuid(uuidTag, classChoosed);
                player.sendSystemMessage(Component.literal("Class chosed: " + classChoosed + " ."));
            }
            else{ player.sendSystemMessage(Component.literal("you alredy have a classes."));}


        }
        return InteractionResult.SUCCESS;
    }


}