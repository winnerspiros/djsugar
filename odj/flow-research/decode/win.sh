cd ~/w; T0=2655
while [ ! -f sep/htdemucs/c5/other.wav ] || [ ! -f sep/htdemucs/c4/other.wav ]; do sleep 10; done
sleep 5; mkdir -p win clips
ffmpeg -v quiet -y -ss $T0 -t 600 -i mix.wav win/mix.wav
for s in vocals drums bass other; do
 ffmpeg -v quiet -y -i sep/htdemucs/c4/$s.wav -i sep/htdemucs/c5/$s.wav -filter_complex concat=n=2:v=0:a=1 /tmp/cat_$s.wav
 ffmpeg -v quiet -y -ss $((T0-2240)) -t 600 -i /tmp/cat_$s.wav win/$s.wav
done
mk(){ src=$1; step=$2; for t in $(seq 0 $step 590); do ffmpeg -v quiet -y -ss $t -t 10 -i win/$src.wav -ac 1 -ar 16000 clips/${src}_$(printf %05.1f $t).ogg; done; }
mk mix 7.5; mk vocals 10; mk other 10; mk bass 20; mk drums 20
ls clips | wc -l; echo WINDONE
nohup ~/v/bin/python ~/shz2.py clips shz_vm.jsonl 0 2 > shz_vm.log 2>&1 &
