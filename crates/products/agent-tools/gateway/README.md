# wt-agent-tool-gateway

Pane observation gateway for WT worlds.

The guest relay polls Byobu panes and sends bounded rendered frames, screen
fingerprints, freshness, current working directory, and the checked-out Git
branch when available over vsock. The host gateway identifies the world from
the accepted socket's peer CID and its currently active libvirt domain, then
keeps each world's latest observation snapshot in memory for Live.
