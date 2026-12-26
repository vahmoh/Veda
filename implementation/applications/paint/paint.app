# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

name=Paint
exe=/system/bin/paint
icon=paint
category=Media
description=Draw and edit pictures
actions=new_picture([width], [height], [background]), open_picture(path), draw_shape(shape, from_x, from_y, to_x, to_y, [color], [fill], [line_width]), draw_line(points, [color], [size], [opacity], [tool]), paint_strokes(strokes, [tool]), draw_text(text, x, y, [size], [color], [font], [width]), fill(x, y, [color], [tolerance], [everywhere]), set_colors([primary], [secondary]), set_tool(tool, [size], [shape]), select([x], [y], [width], [height], [what]), clear([color], [x], [y], [width], [height]), crop([x], [y], [width], [height]), resize([width], [height], [percent], [pixelated]), canvas_size(width, height, [anchor], [color]), rotate(degrees), flip(direction), effect(effect, [amount], [brightness], [contrast]), undo([times]), redo([times]), zoom([percent], [to]), color_at(x, y), save([path]), replace_file(name, path), discard_changes(name)
pinned=true
