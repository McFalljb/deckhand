package main

// The editor's text is the core's piece table (src/core/doc_buffer.odin, W07: the core-owned
// document service holds the authoritative copy; the window keeps a replica of the same type).

import "core"

Text_Buffer :: core.Text_Buffer

tb_init :: core.tb_init
tb_destroy :: core.tb_destroy
tb_len :: core.tb_len
tb_line_count :: core.tb_line_count
tb_insert :: core.tb_insert
tb_delete :: core.tb_delete
tb_byte :: core.tb_byte
tb_chunk :: core.tb_chunk
tb_slice :: core.tb_slice
tb_copy :: core.tb_copy
tb_text :: core.tb_text
tb_line_start :: core.tb_line_start
tb_line_end :: core.tb_line_end
tb_line_of :: core.tb_line_of
tb_line :: core.tb_line
tb_find :: core.tb_find
tb_equal :: core.tb_equal
