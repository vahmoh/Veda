# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Files
exe=/system/bin/files
icon=folder
category=System
description=Browse and manage your files
actions=open_folder(path), go(to), open(item, [in_text_editor]), select([names], [all]), search(text), view([layout], [sort_by], [order], [show_hidden]), new_folder(name, [in]), properties([item]), rename(path, new_name), move(paths, to), copy(paths, to), pack(paths, [name], [in]), checksums(paths), delete(paths), restore(names), empty_trash([names])
pinned=true
taskbar=true
