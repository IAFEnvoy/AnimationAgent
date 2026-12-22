"""Run from the repository root after building Release; uses the Python MCP SDK."""
import asyncio
import base64
import tempfile
from pathlib import Path

from mcp_smoke import call, connect, field

XML = '''<DOMDocument xmlns="http://ns.adobe.com/xfl/2008/" width="160" height="90">
<timelines><DOMTimeline name="S"><layers><DOMLayer name="Box"><frames>
<DOMFrame index="0" duration="8"><elements>
<DOMRectangleObject name="box" x="0" y="0" objectWidth="20" objectHeight="20">
<matrix><Matrix tx="10" ty="10"/></matrix><fill><SolidColor color="#ff0000"/></fill>
</DOMRectangleObject></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline>
</timelines></DOMDocument>'''


async def main(root):
    root = root/'fixture'
    root.mkdir()
    source = root/'DOMDocument.xml'
    source.write_bytes(XML.encode())
    async with connect('mcp-source', root) as (client, _):
        snap = await call(client, 'read_source', include_timeline=True)
        scope = {k: snap[k] for k in ('document', 'revision', 'frame')}
        row = snap['layers'][0]
        assert row['key_editable'], row
        layer = row['id']
        element = row['keyframes'][0]['elements'][0]['id']
        edits = [dict(op='insert_key', layer=layer, frame=3),
                 dict(op='key_transform', layer=layer, frame=3, element=element,
                      x=70, y=10, sx=1, sy=1, rotation=0),
                 dict(op='key_color', layer=layer, frame=3, element=element,
                      mul=[0, 0, 0, 1], add=[0, 1, 0, 0]),
                 {'op': 'copy_key', 'layer': layer, 'from': 0, 'frame': 6},
                 dict(op='key_duration', layer=layer, frame=3, duration=5)]
        preview = await call(client, 'read_source', **scope, preview_frame=3,
                             compare_edits=edits, include_timeline=True)
        assert preview['applied'] is False and preview['changed_pixels'] > 0
        for key in ('frame_image', 'after_image'):
            assert base64.b64decode(preview[key]['data'], validate=True).startswith(b'\x89PNG')
        assert await call(client, 'read_source', include_timeline=True) == snap
        bad = await client.call_tool('apply_source_edits', dict(scope, edits=edits+[edits[0]]))
        assert field(bad, 'is_error', 'isError')
        assert await call(client, 'read_source', include_timeline=True) == snap
        updated = await call(client, 'apply_source_edits', **scope, edits=edits)
        stale = await client.call_tool('read_source', dict(scope, preview_frame=3))
        assert field(stale, 'is_error', 'isError')
        scope['revision'] = updated['revision']
        copy = Path((await call(client, 'save_source_copy', **scope))['copy'])
        assert copy.suffix == '.anicraft' and source.read_bytes() == XML.encode()
    async with connect('mcp-source', copy) as (client, _):
        saved = await call(client, 'read_source', include_timeline=True)
        assert [k['start'] for k in saved['layers'][0]['keyframes']] == [0, 3, 8]
        image = await call(client, 'read_source', preview_frame=3,
                           **{k: saved[k] for k in scope})
        assert image['frame_image'] == preview['after_image']
    print('PASS: preview, rollback, stale guard, save copy, reopen:', preview['changed_pixels'], 'changed pixels')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        asyncio.run(asyncio.wait_for(main(Path(tmp)), timeout=45))
