# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Text Editor
exe=/system/bin/editor
icon=document
category=Productivity
description=Write and edit text documents
actions=new_document([text]), open_file(path), write(text, [where]), read([from_line], [lines]), find(text, [case_sensitive]), replace(find, with, [all], [case_sensitive]), go_to_line(line), select([from_line], [to_line]), undo([times]), redo([times]), save([path]), replace_file(name, path), switch_document(name), close_document([name]), discard_changes(name), view([word_wrap], [line_numbers], [font_size])
pinned=true
