#!/usr/bin/env python3
"""Генерирует проекты Forge-сборок из шаблона: python3 gen-forge.py"""
import os

# метка, версия Forge, Java, loaderVersion, диапазон MC, папка mc/, событие старта, геттер игрока, текст чата, displaytest
T = [
    ("1.16.5", "1.16.5-36.2.39", 8, "[36,)", "[1.16,1.18)", "1.16.5",
     "net.minecraftforge.fml.event.server.FMLServerStartedEvent", "getPlayer", "getMessage", "old"),
    ("1.18.2", "1.18.2-40.2.0", 17, "[40,)", "[1.18,1.19)", "1.18.2",
     "net.minecraftforge.event.server.ServerStartedEvent", "getPlayer", "getMessage", "new"),
    ("1.19.2", "1.19.2-43.2.0", 17, "[43,)", "[1.19,1.20)", "1.19.2",
     "net.minecraftforge.event.server.ServerStartedEvent", "getEntity", "getRawText", "new"),
    ("1.20.1", "1.20.1-47.2.0", 17, "[46,)", "[1.20,)", "1.20.1",
     "net.minecraftforge.event.server.ServerStartedEvent", "getEntity", "getRawText", "new"),
]
DT = {
    # клиенты без мода могут заходить и не видят «несовместимо» в списке серверов
    "old": 'net.minecraftforge.fml.ModLoadingContext.get().registerExtensionPoint(net.minecraftforge.fml.ExtensionPoint.DISPLAYTEST, () -> org.apache.commons.lang3.tuple.Pair.of(() -> net.minecraftforge.fml.network.FMLNetworkConstants.IGNORESERVERONLY, (a, b) -> true));',
    "new": 'net.minecraftforge.fml.ModLoadingContext.get().registerExtensionPoint(net.minecraftforge.fml.IExtensionPoint.DisplayTest.class, () -> new net.minecraftforge.fml.IExtensionPoint.DisplayTest(() -> net.minecraftforge.network.NetworkConstants.IGNORESERVERONLY, (a, b) -> true));',
}
here = os.path.dirname(os.path.abspath(__file__))
tpl = open(os.path.join(here, "templates/ReportForge.java")).read()
toml = open(os.path.join(here, "templates/mods.toml")).read()
for label, forge, java, loader, rng, glue, started, ent, chat, dt in T:
    d = os.path.join(here, f"forge-{label}")
    os.makedirs(os.path.join(d, "src/main/java/net/protocore/report"), exist_ok=True)
    os.makedirs(os.path.join(d, "src/main/resources/META-INF"), exist_ok=True)
    j = (tpl.replace("/*@@STARTED@@*/", started).replace("/*@@ENTITY@@*/", ent)
            .replace("/*@@CHATTEXT@@*/", chat).replace("//@@DISPLAYTEST@@", DT[dt]).replace("//@@IMPORTS@@\n", ""))
    if label == "1.18.2":
        # в 1.18 у PlayerLoggedOutEvent есть только getPlayer()
        pass
    open(os.path.join(d, "src/main/java/net/protocore/report/ReportForge.java"), "w").write(j)
    open(os.path.join(d, "src/main/resources/META-INF/mods.toml"), "w").write(toml)
    pf = {"1.16.5": 6, "1.18.2": 8, "1.19.2": 9, "1.20.1": 15}[label]
    open(os.path.join(d, "src/main/resources/pack.mcmeta"), "w").write('{"pack": {"description": "ProtoCore Report", "pack_format": %d}}\n' % pf)
    settings = f"rootProject.name = 'ProtoCoreReport-forge-{label}'\n"
    if label == "1.16.5":
        settings = "pluginManagement {\n    repositories {\n        maven { url = 'https://maven.minecraftforge.net/' }\n        gradlePluginPortal()\n    }\n}\n" + settings
    open(os.path.join(d, "settings.gradle"), "w").write(settings)
    if label == "1.16.5":
        continue  # для 1.16.5 свой build.gradle (ForgeGradle), см. forge-1.16.5/build.gradle
    open(os.path.join(d, "build.gradle"), "w").write(f"""// сгенерировано gen-forge.py — правь шаблон, а не этот файл
plugins {{
    id 'java-library'
    id 'net.neoforged.moddev.legacyforge' version '2.0.149'
}}

def shared = new Properties()
file('../gradle.properties').withInputStream {{ shared.load(it) }}
version = shared.mod_version
group = 'net.protocore'
base {{ archivesName = 'ProtoCoreReport-forge-{label}' }}

java.toolchain.languageVersion = JavaLanguageVersion.of(17)
tasks.withType(JavaCompile).configureEach {{ options.encoding = 'UTF-8'; options.release = {java} }}

sourceSets.main.java.srcDirs += ['../common/src/main/java', '../mc/{glue}']

legacyForge {{
    version = '{forge}'
    mods {{
        protocore_report {{ sourceSet sourceSets.main }}
    }}
}}

processResources {{
    def props = [version: project.version, loader_range: '{loader}', mc_range: '{rng}']
    inputs.properties props
    filesMatching('META-INF/mods.toml') {{ expand props }}
}}
""")
    print("ok", d)
