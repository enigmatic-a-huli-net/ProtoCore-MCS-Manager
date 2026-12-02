package net.protocore.report;

import net.minecraftforge.common.MinecraftForge;
import net.minecraftforge.event.RegisterCommandsEvent;
import net.minecraftforge.event.ServerChatEvent;
import net.minecraftforge.event.TickEvent;
import net.minecraftforge.event.entity.player.PlayerEvent;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import net.minecraftforge.fml.common.Mod;
import net.protocore.report.core.Commands;
import net.protocore.report.mc.Mc;

/** Баг-трекер ProtoCore — Forge. Только сервер: игрокам ничего ставить не нужно. */
@Mod("protocore_report")
public final class ReportForge {
    private final Mc mc = new Mc();

    public ReportForge() {
        MinecraftForge.EVENT_BUS.register(this);
        net.minecraftforge.fml.ModLoadingContext.get().registerExtensionPoint(net.minecraftforge.fml.IExtensionPoint.DisplayTest.class, () -> new net.minecraftforge.fml.IExtensionPoint.DisplayTest(() -> net.minecraftforge.network.NetworkConstants.IGNORESERVERONLY, (a, b) -> true));
    }

    @SubscribeEvent
    public void onStarted(net.minecraftforge.event.server.ServerStartedEvent e) {
        mc.started(e.getServer());
    }

    @SubscribeEvent
    public void onTick(TickEvent.ServerTickEvent e) {
        if (e.phase == TickEvent.Phase.END) {
            mc.tick();
        }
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
        if (mc.core.chat(mc.player(e.getPlayer()), e.getRawText())) {
            e.setCanceled(true);
        }
    }
}
