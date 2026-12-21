# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Terminal
exe=/system/bin/terminal
icon=terminal
category=System
description=Command line with a built-in shell
actions=run_command(command), run_risky_command(command), read_output([lines]), wait_for_command([seconds]), interrupt(), clear_screen(), set_text_size(points)
pinned=true
