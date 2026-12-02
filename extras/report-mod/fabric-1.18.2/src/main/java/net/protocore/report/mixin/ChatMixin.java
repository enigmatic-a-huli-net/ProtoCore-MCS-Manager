package net.protocore.report.mixin;

import net.minecraft.network.protocol.game.ServerboundChatPacket;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.network.ServerGamePacketListenerImpl;
import net.protocore.report.ReportFabric;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** В Fabric API для 1.16–1.18 нет события чата — ответы для репорта забираем здесь. */
@Mixin(ServerGamePacketListenerImpl.class)
public abstract class ChatMixin {
    @Shadow
    public ServerPlayer player;

    @Inject(method = "handleChat(Lnet/minecraft/network/protocol/game/ServerboundChatPacket;)V", at = @At("HEAD"), cancellable = true)
    private void protocore$chat(ServerboundChatPacket packet, CallbackInfo ci) {
        if (ReportFabric.chat(player, packet.getMessage())) {
            ci.cancel();
        }
    }
}
