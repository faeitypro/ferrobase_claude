package com.technological_cities.cities_of_technologies.block.custom;


import com.technological_cities.cities_of_technologies.sound.ModSounds;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;

import net.minecraft.sounds.SoundSource;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.block.state.properties.BooleanProperty;


public class alarm_detector extends Block {

    public static final BooleanProperty POWERED = BlockStateProperties.POWERED;

    public alarm_detector(Properties pProperties) {
        super(pProperties);
        this.registerDefaultState(this.stateDefinition.any().setValue(POWERED, false));
    }

    @Override
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(POWERED);
    }

    @Override
    public void neighborChanged(BlockState state, Level level, BlockPos pos, Block block, BlockPos fromPos, boolean isMoving) {
        if (!level.isClientSide) {
            boolean isPowered = level.hasNeighborSignal(pos);
            boolean wasPowered = state.getValue(POWERED);

            if (isPowered && !wasPowered) {
                // update propreties
                level.setBlock(pos, state.setValue(POWERED, true), 3);

                // play custom sound
                    level.playSound(null, pos, ModSounds.ALARM_DETECTOR.get(), SoundSource.BLOCKS, 5.0F, 5.0F);
                    level.scheduleTick(pos, this, 2000);

            } else if (!isPowered && wasPowered) {
                // update redstone
                level.setBlock(pos, state.setValue(POWERED, false), 3);
            }
        }
    }
}