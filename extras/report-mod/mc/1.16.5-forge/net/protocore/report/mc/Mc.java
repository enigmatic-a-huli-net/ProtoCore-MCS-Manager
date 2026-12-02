package net.protocore.report.mc;

import net.minecraft.util.text.TextFormatting;
import net.minecraft.advancements.Advancement;
import net.minecraft.advancements.AdvancementProgress;
import net.minecraft.advancements.AdvancementRewards;
import net.minecraft.advancements.Criterion;
import net.minecraft.advancements.DisplayInfo;
import net.minecraft.advancements.FrameType;
import net.minecraft.advancements.criterion.ImpossibleTrigger;
import net.minecraft.command.CommandSource;
import net.minecraft.nbt.CompoundNBT;
import net.minecraft.nbt.ListNBT;
import net.minecraft.nbt.StringNBT;
import net.minecraft.util.text.ITextComponent;
import net.minecraft.util.text.IFormattableTextComponent;
import net.minecraft.network.play.server.SAdvancementInfoPacket;
import net.minecraft.util.ResourceLocation;
import net.minecraft.server.MinecraftServer;
import net.minecraft.entity.player.ServerPlayerEntity;
import net.minecraft.inventory.IInventory;
import net.minecraft.inventory.Inventory;
import net.minecraft.inventory.container.SimpleNamedContainerProvider;
import net.minecraft.entity.player.PlayerInventory;
import net.minecraft.inventory.container.ChestContainer;
import net.minecraft.inventory.container.ClickType;
import net.minecraft.inventory.container.ContainerType;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.protocore.report.core.Core;
import net.protocore.report.core.Platform;
import net.protocore.report.core.Ui;

import java.io.File;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;

/** Minecraft 1.16.5 — Forge (имена классов MCP; сгенерировано gen-forge1165-glue.py) (общий код для Forge и Fabric). */
public final class Mc implements Platform {
    private static final ResourceLocation HINT_ID = new ResourceLocation("protocore_report", "hint");

    public final Core core = new Core();
    private MinecraftServer server;
    /** Тосты, которые надо убрать через пару секунд (тик → игроки). */
    private final List<Object[]> hide = new ArrayList<>();
    private long tick;

    public void started(MinecraftServer s) {
        server = s;
        core.start(this);
    }

    public void tick() {
        tick++;
        core.tick();
        if (!hide.isEmpty()) {
            hide.removeIf(h -> {
                if ((long) h[0] > tick) {
                    return false;
                }
                SAdvancementInfoPacket pk = new SAdvancementInfoPacket(false, java.util.Collections.<Advancement>emptyList(), java.util.Collections.singleton(HINT_ID), java.util.Collections.<ResourceLocation, AdvancementProgress>emptyMap());
                for (Object o : (List<?>) h[1]) {
                    ServerPlayerEntity p = (ServerPlayerEntity) o;
                    if (!p.hasDisconnected()) {
                        p.connection.send(pk);
                    }
                }
                return true;
            });
        }
    }

    public Platform.Player player(ServerPlayerEntity p) {
        return new P(p);
    }

    public Platform.Player player(CommandSource s) throws com.mojang.brigadier.exceptions.CommandSyntaxException {
        return new P(s.getPlayerOrException());
    }

    public static boolean admin(CommandSource s) {
        return s.hasPermission(4);
    }

    // ===================================================================== Platform

    @Override
    public File serverDir() {
        return server.getServerDirectory();
    }

    @Override
    public Collection<? extends Platform.Player> players() {
        List<P> out = new ArrayList<>();
        for (ServerPlayerEntity p : server.getPlayerList().getPlayers()) {
            out.add(new P(p));
        }
        return out;
    }

    @Override
    public void toast(Collection<? extends Platform.Player> to, String title, String description) {
        Map<String, Criterion> crit = java.util.Collections.singletonMap("t", new Criterion(new ImpossibleTrigger.Instance()));
        String[][] req = {{"t"}};
        DisplayInfo display = new DisplayInfo(new ItemStack(Items.WRITABLE_BOOK), new net.minecraft.util.text.StringTextComponent(title), new net.minecraft.util.text.StringTextComponent(description),
                null, FrameType.TASK, true, false, true);
        Advancement parent = server.getAdvancements().getAdvancement(new ResourceLocation("story/root"));
        Advancement adv = new Advancement(HINT_ID, parent, display, AdvancementRewards.EMPTY, crit, req);
        AdvancementProgress progress = new AdvancementProgress();
        progress.update(crit, req);
        progress.grantProgress("t");
        SAdvancementInfoPacket show = new SAdvancementInfoPacket(false, java.util.Collections.singletonList(adv), java.util.Collections.<ResourceLocation>emptySet(), java.util.Collections.singletonMap(HINT_ID, progress));
        List<ServerPlayerEntity> sent = new ArrayList<>();
        for (Platform.Player x : to) {
            ServerPlayerEntity p = ((P) x).p;
            p.connection.send(show);
            sent.add(p);
        }
        hide.add(new Object[]{tick + 40, sent});
    }

    @Override
    public void check() {
        for (Ui.Icon i : Ui.Icon.values()) {
            button(new Ui.Button(i, "x", Ui.Color.RED, "y"));
        }
        text(new Ui.Text().add("x", Ui.Color.RED));
        toast(java.util.Collections.<P>emptyList(), "t", "d");
    }

    // ===================================================================== игрок

    private final class P implements Platform.Player {
        final ServerPlayerEntity p;

        P(ServerPlayerEntity p) {
            this.p = p;
        }

        @Override
        public UUID uuid() {
            return p.getUUID();
        }

        @Override
        public String name() {
            return p.getName().getString();
        }

        @Override
        public boolean op() {
            return p.hasPermissions(2);
        }

        @Override
        public String world() {
            return p.getLevel().dimension().location().toString();
        }

        @Override
        public double x() {
            return p.getX();
        }

        @Override
        public double y() {
            return p.getY();
        }

        @Override
        public double z() {
            return p.getZ();
        }

        @Override
        public void send(Ui.Text t) {
            p.sendMessage(text(t), net.minecraft.util.Util.NIL_UUID);
        }

        @Override
        public void open(Ui.Menu m) {
            Inventory c = new Inventory(m.rows * 9);
            for (int i = 0; i < m.slots.length; i++) {
                if (m.slots[i] != null) {
                    c.setItem(i, button(m.slots[i]));
                }
            }
            ContainerType<?> type = m.rows == 6 ? ContainerType.GENERIC_9x6 : ContainerType.GENERIC_9x3;
            p.openMenu(new SimpleNamedContainerProvider((id, inv, pl) -> new Chest(type, id, inv, c, m.rows, this, m), new net.minecraft.util.text.StringTextComponent(m.title)));
        }

        @Override
        public void close() {
            p.closeContainer();
        }
    }

    /** Окно-сундук: предметы — кнопки, забрать их нельзя. */
    private final class Chest extends ChestContainer {
        final P owner;
        final Ui.Menu menu;

        Chest(ContainerType<?> type, int id, PlayerInventory inv, IInventory c, int rows, P owner, Ui.Menu menu) {
            super(type, id, inv, c, rows);
            this.owner = owner;
            this.menu = menu;
        }

        @Override
        public ItemStack clicked(int slot, int button, ClickType clickType, net.minecraft.entity.player.PlayerEntity player) {
            // 1.16: предмет «в руке» хранится в инвентаре игрока; возвращаем окну исходный вид
            player.inventory.setCarried(ItemStack.EMPTY);
            if (player instanceof ServerPlayerEntity) {
                ServerPlayerEntity sp = (ServerPlayerEntity) player;
                sp.refreshContainer(this);
                sp.connection.send(new net.minecraft.network.play.server.SSetSlotPacket(-1, -1, ItemStack.EMPTY));
            }
            core.click(owner, menu, slot);
            // в 1.16 клиент ждёт в ответ тот же предмет, иначе считает клик отклонённым
            return slot >= 0 && slot < slots.size() ? slots.get(slot).getItem().copy() : ItemStack.EMPTY;
        }

        @Override
        public ItemStack quickMoveStack(net.minecraft.entity.player.PlayerEntity player, int index) {
            return ItemStack.EMPTY;
        }

        @Override
        public boolean stillValid(net.minecraft.entity.player.PlayerEntity player) {
            return true;
        }
    }

    // ===================================================================== текст и предметы

    static IFormattableTextComponent text(Ui.Text t) {
        IFormattableTextComponent out = new net.minecraft.util.text.StringTextComponent("");
        for (int i = 0; i < t.parts.size(); i++) {
            out.append(new net.minecraft.util.text.StringTextComponent(t.parts.get(i)).withStyle(TextFormatting.valueOf(t.colors.get(i).name())));
        }
        return out;
    }

    static Item icon(Ui.Icon i) {
        switch (i) {
            case REDSTONE: return Items.REDSTONE;
            case WRITABLE_BOOK: return Items.WRITABLE_BOOK;
            case GLOWSTONE_DUST: return Items.GLOWSTONE_DUST;
            case BARRIER: return Items.BARRIER;
            case MAP: return Items.MAP;
            case ARROW: return Items.ARROW;
            case GRASS_BLOCK: return Items.GRASS_BLOCK;
            default: return Items.PAPER;
        }
    }

    static ItemStack button(Ui.Button b) {
        ItemStack s = new ItemStack(icon(b.icon));
        TextFormatting color = TextFormatting.valueOf(b.color.name());
        s.setHoverName(new net.minecraft.util.text.StringTextComponent(b.name).withStyle(st -> st.withItalic(false).withColor(color)));
        if (b.lore.length > 0) {
            ListNBT lore = new ListNBT();
            for (String x : b.lore) {
                lore.add(StringNBT.valueOf(ITextComponent.Serializer.toJson(new net.minecraft.util.text.StringTextComponent(x).withStyle(st -> st.withItalic(false).withColor(TextFormatting.GRAY)))));
            }
            CompoundNBT display = s.getOrCreateTagElement("display");
            display.put("Lore", lore);
        }
        return s;
    }
}
