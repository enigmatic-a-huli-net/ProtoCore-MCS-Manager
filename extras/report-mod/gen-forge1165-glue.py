#!/usr/bin/env python3
"""Forge 1.16.5 использует имена классов MCP (TextFormatting, ServerPlayerEntity…), но
официальные имена методов. Этот скрипт делает mc/1.16.5-forge из mc/1.16.5 (Fabric, mojmap)."""
import os, re
here = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(here, "mc/1.16.5/net/protocore/report/mc/Mc.java")).read()
# полное имя mojmap → полное имя MCP
FQ = {
    "net.minecraft.ChatFormatting": "net.minecraft.util.text.TextFormatting",
    "net.minecraft.advancements.critereon.ImpossibleTrigger": "net.minecraft.advancements.criterion.ImpossibleTrigger",
    "net.minecraft.commands.CommandSourceStack": "net.minecraft.command.CommandSource",
    "net.minecraft.nbt.CompoundTag": "net.minecraft.nbt.CompoundNBT",
    "net.minecraft.nbt.ListTag": "net.minecraft.nbt.ListNBT",
    "net.minecraft.nbt.StringTag": "net.minecraft.nbt.StringNBT",
    "net.minecraft.network.chat.Component": "net.minecraft.util.text.ITextComponent",
    "net.minecraft.network.chat.MutableComponent": "net.minecraft.util.text.IFormattableTextComponent",
    "net.minecraft.network.chat.TextComponent": "net.minecraft.util.text.StringTextComponent",
    "net.minecraft.network.protocol.game.ClientboundUpdateAdvancementsPacket": "net.minecraft.network.play.server.SAdvancementInfoPacket",
    "net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket": "net.minecraft.network.play.server.SSetSlotPacket",
    "net.minecraft.resources.ResourceLocation": "net.minecraft.util.ResourceLocation",
    "net.minecraft.server.level.ServerPlayer": "net.minecraft.entity.player.ServerPlayerEntity",
    "net.minecraft.world.Container": "net.minecraft.inventory.IInventory",
    "net.minecraft.world.SimpleContainer": "net.minecraft.inventory.Inventory",
    "net.minecraft.world.SimpleMenuProvider": "net.minecraft.inventory.container.SimpleNamedContainerProvider",
    "net.minecraft.world.entity.player.Inventory": "net.minecraft.entity.player.PlayerInventory",
    "net.minecraft.world.entity.player.Player": "net.minecraft.entity.player.PlayerEntity",
    "net.minecraft.world.inventory.ChestMenu": "net.minecraft.inventory.container.ChestContainer",
    "net.minecraft.world.inventory.ClickType": "net.minecraft.inventory.container.ClickType",
    "net.minecraft.world.inventory.MenuType": "net.minecraft.inventory.container.ContainerType",
    "net.minecraft.world.item.Item": "net.minecraft.item.Item",
    "net.minecraft.world.item.ItemStack": "net.minecraft.item.ItemStack",
    "net.minecraft.world.item.Items": "net.minecraft.item.Items",
    "net.minecraft.Util": "net.minecraft.util.Util",
}
s = src
# 1) полные имена в коде (самые длинные первыми)
for k in sorted(FQ, key=len, reverse=True):
    s = re.sub(re.escape(k) + r"\b", "@@" + FQ[k] + "@@", s)
# 2) короткие имена: сначала те, чьё новое имя совпадает с чужим старым (Inventory)
short = {k.rsplit(".", 1)[1]: v.rsplit(".", 1)[1] for k, v in FQ.items()}
order = ["Inventory", "SimpleContainer"] + [k for k in short if k not in ("Inventory", "SimpleContainer")]
parts = re.split(r"(@@[^@]+@@)", s)
for name in order:
    for i, p in enumerate(parts):
        if p.startswith("@@"):
            continue
        parts[i] = re.sub(r"(?<![\w.])" + name + r"\b", "##" + short[name] + "##", p)
s = "".join(parts).replace("##", "")
s = re.sub(r"@@([^@]+)@@", r"\1", s)
s = s.replace("ImpossibleTrigger.TriggerInstance", "ImpossibleTrigger.Instance")
s = s.replace("/** Minecraft 1.16.5 (Java 8)", "/** Minecraft 1.16.5 — Forge (имена классов MCP; сгенерировано gen-forge1165-glue.py)")
out = os.path.join(here, "mc/1.16.5-forge/net/protocore/report/mc")
os.makedirs(out, exist_ok=True)
open(os.path.join(out, "Mc.java"), "w").write(s)
print("ok")
