# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Interceptor
exe=/system/bin/interceptor
icon=siren
category=Games
description=Police pursuits through Veda Bay
actions=start_mission(mission), quick_chase([suspect], [time_of_day], [weather], [traffic], [backup]), start_patrol([time_of_day], [weather]), pause(), resume(), restart(), quit_to_menu(), change_settings([sound_effects], [music], [speed_units], [camera], [statistics], [full_screen])
pinned=true
