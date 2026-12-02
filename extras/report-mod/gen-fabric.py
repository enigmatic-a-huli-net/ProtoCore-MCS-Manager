#!/usr/bin/env python3
"""Генерирует проекты Fabric-сборок из одного шаблона: python3 gen-fabric.py"""
import os, shutil

# метка, версия MC для сборки, Fabric API, Java, диапазон MC в fabric.mod.json, папка mc/, точка входа
T = [
    ("1.16.5", "1.16.5", "0.42.0+1.16", 8, ">=1.16 <1.18", "1.16.5", "v1"),
    ("1.18.2", "1.18.2", "0.77.0+1.18.2", 17, ">=1.18 <1.19", "1.18.2", "v1"),
    ("1.19.2", "1.19.2", "0.77.0+1.19.2", 17, ">=1.19 <1.20", "1.19.2", "v2"),
    ("1.20.1", "1.20.1", "0.92.12+1.20.1", 17, ">=1.20 <1.21", "1.20.1", "v2"),
    ("1.21.1", "1.21.1", "0.116.18+1.21.1", 21, ">=1.21 <1.21.11", "1.21.1", "v2"),
    ("1.21.11", "1.21.11", "0.141.6+1.21.11", 21, ">=1.21.11 <26.1", "1.21.11", "v2"),
    ("26.1", "26.1.2", "0.155.3+26.1.2", 25, ">=26.1 <26.2", "26.1", "v2"),
    ("26.2", "26.2", "0.161.0+26.2", 25, ">=26.2 <26.3", "26.2", "v2"),
    ("26.3", "26.3", "0.168.0+26.3", 25, ">=26.3", "26.3", "v2"),
]
here = os.path.dirname(os.path.abspath(__file__))
for label, mc, api, java, rng, glue, entry in T:
    d = os.path.join(here, f"fabric-{label}")
    os.makedirs(os.path.join(d, "src/main/java/net/protocore/report"), exist_ok=True)
    os.makedirs(os.path.join(d, "src/main/resources"), exist_ok=True)
    obf = not mc.startswith("26")
    open(os.path.join(d, "settings.gradle"), "w").write(f"""pluginManagement {{
    repositories {{
        maven {{ url = 'https://maven.fabricmc.net/' }}
        gradlePluginPortal()
    }}
    resolutionStrategy {{
        eachPlugin {{
            // у «net.fabricmc.fabric-loom» (без перемаппинга, для 26+) нет маркера плагина
            if (requested.id.id.startsWith('net.fabricmc.fabric-loom')) useModule("net.fabricmc:fabric-loom:${{requested.version}}")
        }}
    }}
}}
rootProject.name = 'ProtoCoreReport-fabric-{label}'
""")
    mappings = "    mappings loom.officialMojangMappings()\n" if obf else ""
    mod = "modImplementation" if obf else "implementation"
    plugin = "fabric-loom" if obf else "net.fabricmc.fabric-loom"
    open(os.path.join(d, "build.gradle"), "w").write(f"""// сгенерировано gen-fabric.py — правь шаблон, а не этот файл
plugins {{
    id '{plugin}' version '1.19.7'
}}

def shared = new Properties()
file('../gradle.properties').withInputStream {{ shared.load(it) }}
version = shared.mod_version
group = 'net.protocore'
base {{ archivesName = 'ProtoCoreReport-fabric-{label}' }}

sourceSets.main.java.srcDirs += ['../common/src/main/java', '../mc/{glue}']

dependencies {{
    minecraft 'com.mojang:minecraft:{mc}'
{mappings}    {mod} 'net.fabricmc:fabric-loader:0.16.10'
    {mod} 'net.fabricmc.fabric-api:fabric-api:{api}'
}}

java.toolchain.languageVersion = JavaLanguageVersion.of({max(java, 17) if java != 8 else 17})
tasks.withType(JavaCompile).configureEach {{ options.encoding = 'UTF-8'; options.release = {java} }}

processResources {{
    def props = [version: project.version, mc_range: '{rng}']
    inputs.properties props
    filesMatching('fabric.mod.json') {{ expand props }}
}}
""")
    fmj = open(os.path.join(here, "templates/fabric.mod.json")).read()
    # зависим от модулей Fabric API, а не от «fabric-api»: в старых версиях у него другой id («fabric»)
    mods = ["fabric-lifecycle-events-v1", "fabric-networking-api-v1"] + (["fabric-command-api-v1"] if entry == "v1" else ["fabric-command-api-v2", "fabric-message-api-v1"])
    fmj = fmj.replace('"fabric-api": "*",', "".join('"%s": "*",\n    ' % m for m in mods).rstrip())
    if entry == "v1":
        fmj = fmj.replace('"depends"', '"mixins": ["protocore_report.mixins.json"],\n  "depends"')
        os.makedirs(os.path.join(d, "src/main/java/net/protocore/report/mixin"), exist_ok=True)
        shutil.copy(os.path.join(here, "templates/v1/mixin/ChatMixin.java"), os.path.join(d, "src/main/java/net/protocore/report/mixin/ChatMixin.java"))
        shutil.copy(os.path.join(here, "templates/v1/protocore_report.mixins.json"), os.path.join(d, "src/main/resources/protocore_report.mixins.json"))
    open(os.path.join(d, "src/main/resources/fabric.mod.json"), "w").write(fmj)
    shutil.copy(os.path.join(here, f"templates/ReportFabric-{entry}.java"), os.path.join(d, "src/main/java/net/protocore/report/ReportFabric.java"))
    print("ok", d)
