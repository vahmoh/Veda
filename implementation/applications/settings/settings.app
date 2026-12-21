# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Settings
exe=/system/bin/settings
icon=settings
category=System
description=Wallpaper, screensaver, lock screen, network, Bluetooth, display and system details
actions=show_page(page), show_licences([part]), list_models(), set_agent_model(model), set_screensaver([screensaver], [minutes], [show_time]), start_screensaver([screensaver]), rename_agent(name)
pinned=true
