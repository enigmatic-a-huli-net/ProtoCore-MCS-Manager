package net.protocore.report;

import net.minecraft.server.level.ServerPlayer;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.bus.api.SubscribeEvent;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.common.NeoForge;
import net.neoforged.neoforge.event.RegisterCommandsEvent;
import net.neoforged.neoforge.event.ServerChatEvent;
import net.neoforged.neoforge.event.entity.player.PlayerEvent;
import net.neoforged.neoforge.event.server.ServerStartedEvent;
import net.neoforged.neoforge.event.tick.ServerTickEvent;
import net.protocore.report.core.Commands;
import net.protocore.report.mc.Mc;

/** Баг-трекер ProtoCore — NeoForge. Только сервер: игрокам ничего ставить не нужно. */
@Mod("protocore_report")
public final class ReportMod {
    private final Mc mc = new Mc();

    public ReportMod(IEventBus modBus) {
        NeoForge.EVENT_BUS.register(this);
    }

    @SubscribeEvent
    public void onStarted(ServerStartedEvent e) {
        mc.started(e.getServer());
    }

    @SubscribeEvent
    public void onTick(ServerTickEvent.Post e) {
        mc.tick();
    }

    @SubscribeEvent
    public void onLogout(PlayerEvent.PlayerLoggedOutEvent e) {
        mc.core.logout(e.getEntity().getUUID());
    }

    @SubscribeEvent
    public void onCommands(RegisterCommandsEvent e) {
        Commands.register(e.getDispatcher(), mc.core, mc::player, Mc::admin);
    }

    @SubscribeEvent
    public void onChat(ServerChatEvent e) {
        ServerPlayer p = e.getPlayer();
        if (mc.core.chat(mc.player(p), e.getRawText())) {
            e.setCanceled(true);
        }
    }
}
