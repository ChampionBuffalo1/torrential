import { expect, test } from "bun:test";
import { segmentsFrom } from "./prime";

test("reading ahead starts at the segment that holds the playhead", () => {
  const playlist =
    '#EXTM3U\n#EXT-X-MAP:URI="video/init.mp4"\n#EXTINF:4.000,\nvideo/0.m4s\n#EXTINF:4.000,\nvideo/1.m4s\n#EXTINF:2.000,\nvideo/2.m4s\n#EXT-X-ENDLIST\n';
  expect(segmentsFrom(playlist, 0)).toEqual(["video/0.m4s", "video/1.m4s", "video/2.m4s"]);
  expect(segmentsFrom(playlist, 4)).toEqual(["video/1.m4s", "video/2.m4s"]);
  expect(segmentsFrom(playlist, 9.5)).toEqual(["video/2.m4s"]);
});
