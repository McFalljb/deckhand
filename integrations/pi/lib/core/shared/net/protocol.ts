// Made by scripts/share-link.mjs from schema/v2/protocol.gen.ts. Don't edit: change it there, and run the script.

export const PROTOCOL = { speaks: 2, accepts: 2 } as const;
export const HEADER_BYTES = 9;
export const FRAME_BYTES_MAX = 16777216;
export const HELLO_BYTES_MAX = 16384;
export const CLIENT_BYTES_MAX = 16711680;
export const CHUNK_BYTES_MAX = 65536;
export const VIEWS_BYTES_MAX = 268435456;
export const DOC_BYTES_MAX = 20971520;
export const IMAGE_BYTES_MAX = 20971520;
export const COLUMNS_MAX = 2000;
export const ROWS_MAX = 1000;
export const DOC_EDIT_BYTES_MAX = 1048576;
export const DOC_OPS_MAX = 1000;
export type * from "../../../../../../schema/v2/protocol.gen.ts";
