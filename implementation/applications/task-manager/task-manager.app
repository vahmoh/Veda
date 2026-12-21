# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Task Manager
exe=/system/bin/task-manager
icon=monitor
category=System
description=Processes, CPU and memory usage
actions=list_processes([sort_by], [kind], [name], [limit]), show_processes([sort_by], [search]), show_performance([graph]), read_performance(), end_process([name], [pid])
pinned=false
