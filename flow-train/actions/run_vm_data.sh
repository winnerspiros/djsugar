#!/bin/bash
# On the host: stream the decoded TrR1cND tar and the songs to VM $1 (zone $2) over ssh.
G="$HOME/google-cloud-sdk/bin/gcloud --quiet"; B=gs://djbench-9ba4c46399/recreate/TrR1cND
$G storage cat $B/decode_audio_flac.tar | $G compute ssh "$1" --zone "$2" --command 'mkdir -p ~/act/dec && tar xf - -C ~/act/dec'
$G storage cp "$B/actv2_songs/*" /tmp/actsongs/ && tar cf - -C /tmp/actsongs . | $G compute ssh "$1" --zone "$2" --command 'mkdir -p ~/act/songs && tar xf - -C ~/act/songs'
