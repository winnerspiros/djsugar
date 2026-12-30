// vim: expandtab:tabstop=4:shiftwidth=4

wasd = {
    "l": false,
    "r": false,
}
resume_action = {
    "[Channel1]": null
}

console.m = (arg) => console.log("emmmmmma", JSON.stringify(arg));

SteamDeck = {
    // Mandatory function for mixxx controllers
    init: function(id) {
        this.timers = {};
        console.m("init: " + id);
        // this.id = id;
        this.controller = new HIDController();
        mycontroller = this.controller;
        packet = new HIDPacket("control", 0, undefined, [0x01, 0x00, 0x09]);
        this.packet = packet;
        // packet.addControl("hid","R2", 8,"B", 0x01, false, function(field) { engine.setValue("[Channel2]","LoadSelectedTrack", field.value); });
        // packet.addControl("hid","L2", 8,"B", 0x02, false, function(field) { engine.setValue("[Channel1]","LoadSelectedTrack", field.value); });
        // packet.addControl("[Channel2]", "pfl", 8,"B", 0x01, false, function(field) {
        //     if (field.value) {
        //         val = !engine.getValue("[Channel2]", "pfl")
        //         wasd["r"] = val
        //         engine.setValue("[Channel2]", "pfl", val)
        //     }
        // });

        trigger_sensitivty = 50
        packet.addControl("hid", "r_trigger", 8,"B", 0x01, false, function(field) {
            wasd["r_lock"] = true
            if (field.value) {
                val = wasd["r"] = !wasd["r"]
                engine.setValue("[Channel2]", "pfl", val)
            }
        });
        packet.addControl("hid","r_trigger_amount", 46, "h", undefined, false, function(field) {
            if (field.value == 0) {
                wasd["r_lock"] = false
            }
            if (wasd["r_lock"]) {
                return
            }
            val = wasd["r"]
            if (field.value > 50) {
                engine.setValue("[Channel2]", "pfl", !val)
            } else {
                engine.setValue("[Channel2]", "pfl", val)
            }
        });
        packet.addControl("hid", "l_trigger", 8,"B", 0x02, false, function(field) {
            wasd["l_lock"] = true
            if (field.value) {
                val = wasd["l"] = !wasd["l"]
                engine.setValue("[Channel1]", "pfl", val)
            }
        });
        packet.addControl("hid","l_trigger_amount", 44, "h", undefined, false, function(field) {
            if (field.value == 0) {
                wasd["l_lock"] = false
            }
            if (wasd["l_lock"]) {
                return
            }
            val = wasd["l"]
            if (field.value > 50) {
                engine.setValue("[Channel1]", "pfl", !val)
            } else {
                engine.setValue("[Channel1]", "pfl", val)
            }
        });
        packet.setMinDelta("hid", "r_stick_x", 100);

        packet.addControl("[Channel1]","play", 10,"B", 0x40); // for some reason, only this works really well
        packet.addControl("[Channel2]","play", 11,"B", 0x04); // for some reason, only this works really well

        packet.addControl("buttons","l_stick_touch", 13,"B", 0x40, false, function(field) {
            channel = "[Channel1]";
            playposition = engine.getValue(channel, "playposition");
            track_samples = engine.getValue(channel, "track_samples");
            cue_point = engine.getValue(channel, "cue_point") / track_samples;
            hotcue_1_position = engine.getValue(channel, "hotcue_1_position") / track_samples;
            hotcue_2_position = engine.getValue(channel, "hotcue_2_position") / track_samples;
            hotcue_3_position = engine.getValue(channel, "hotcue_3_position") / track_samples;
            hotcue_4_position = engine.getValue(channel, "hotcue_4_position") / track_samples;

            delta_e = 0.001
            cue_selected = Math.abs(cue_point - playposition) < delta_e;
            hotcue_1_selected = Math.abs(hotcue_1_position - playposition) < delta_e;
            hotcue_2_selected = Math.abs(hotcue_2_position - playposition) < delta_e;
            hotcue_3_selected = Math.abs(hotcue_3_position - playposition) < delta_e;
            hotcue_4_selected = Math.abs(hotcue_4_position - playposition) < delta_e;

            action = cue_selected ? "cue_default" :
                 hotcue_1_selected ? "hotcue_1_activate" :
                 hotcue_2_selected ? "hotcue_2_activate" :
                 hotcue_3_selected ? "hotcue_3_activate" :
                 hotcue_4_selected ? "hotcue_4_activate" :
                 resume_action[channel];

            // half = track_samples / 2
            if (engine.getValue(channel, "play") && (field.value == true))
                return;
            if (!action)
                return
                    if (!engine.getValue(channel, "play") && !action)
                        return;
            resume_action[channel] = action;
            engine.setValue(channel, action, field.value);
            if (!field.value) {
                resume_action[channel] = null
            }
        });

        packet.addControl("buttons","r_stick_touch", 13,"B", 0x80, false, function(field) {
            channel = "[Channel2]";
            playposition = engine.getValue(channel, "playposition");
            track_samples = engine.getValue(channel, "track_samples");
            cue_point = engine.getValue(channel, "cue_point") / track_samples;
            hotcue_1_position = engine.getValue(channel, "hotcue_1_position") / track_samples;
            hotcue_2_position = engine.getValue(channel, "hotcue_2_position") / track_samples;
            hotcue_3_position = engine.getValue(channel, "hotcue_3_position") / track_samples;
            hotcue_4_position = engine.getValue(channel, "hotcue_4_position") / track_samples;

            delta_e = 0.001
            cue_selected = Math.abs(cue_point - playposition) < delta_e;
            hotcue_1_selected = Math.abs(hotcue_1_position - playposition) < delta_e;
            hotcue_2_selected = Math.abs(hotcue_2_position - playposition) < delta_e;
            hotcue_3_selected = Math.abs(hotcue_3_position - playposition) < delta_e;
            hotcue_4_selected = Math.abs(hotcue_4_position - playposition) < delta_e;

            action = cue_selected ? "cue_default" :
                 hotcue_1_selected ? "hotcue_1_activate" :
                 hotcue_2_selected ? "hotcue_2_activate" :
                 hotcue_3_selected ? "hotcue_3_activate" :
                 hotcue_4_selected ? "hotcue_4_activate" :
                 resume_action[channel];

            // half = track_samples / 2
            if (engine.getValue(channel, "play") && (field.value == true))
                return;
            if (!action)
                return
            if (!engine.getValue(channel, "play") && !action)
                return;
            resume_action[channel] = action;
            engine.setValue(channel, action, field.value);
            if (!field.value) {
                resume_action[channel] = null
            }
        });

        // packet.addControl("[Channel2]","jog_touch", 10,"B", 0x04); // for some reason, only this works really well
        // packet.addControl("[Channel1]","jog_touch", 10,"B", 0x02); // for some reason, only this works really well
        // packet.addControl("[Channel2]","jog_touch", 10,"B", 0x10); // for some reason, only this works really well
        // packet.addControl("[Channel1]","jog_touch", 10,"B", 0x08); // for some reason, only this works really well

        // this.controller.startAutoRepeatTimer = function(timer_id,interval) {
        //     if (controller.timers[timer_id])
        //         return;
        //     controller.timers[timer_id] = engine.beginTimer(
        //         interval,
        //         "SteamDeck.controller.autorepeatTimer()"
        //     );
        // }

        // packet.addControl("buttons","arrow_up", 9,"B", 0x01, false, function(field) {
        //     callback = function() {
        //         engine.setValue("[Library]","MoveUp", field.value);
        //     }
        //     mycontroller.setAutoRepeat("buttons", "arrow_up", callback, 100);
        // });

        that = this;
        packet.addControl("buttons","arrow_up", 9,"B", 0x01, false, function(field) {
            if (channel = twodeck()) {
                if (field.value) {
                    engine.setValue(channel, "loop_double", true);
                }
                return;
            }

            // I can do better than mixxx's provided autoRepeat
            if (that.timers["buttons.arrow_up"]) {
                engine.stopTimer(that.timers["buttons.arrow_up"]);
                that.timers["buttons.arrow_up"] = null;
                return;
            }
            that.timers["buttons.arrow_up"] = engine.beginTimer(100, function() {
                engine.setValue("[Library]","MoveUp", field.value);
                // engine.setValue("[Playlist]","SelectPrevTrack", field.value);
            })
        });
        function twodeck() {
            modifiers = SteamDeck.controller.modifiers.modifiers;
            l = modifiers.l1 || modifiers.l5 || modifiers.l4
            r = modifiers.r1 || modifiers.r5 || modifiers.r4
            return l ? "[Channel1]" : r ? "[Channel2]" : null;
        }
        packet.addControl("buttons","a", 8,"B", 0x80, false, function(field) { /*
        if (field.value && (channel = twodeck())) {
            // if (engine.getValue(channel, "loop_in") && engine.getValue(channel, "loop_out")) {
            // engine.setValue(channel, "beatloop_activate", false);
            // if (!engine.getValue(channel, "loop_enabled") && engine.getValue(channel, "loop_in") && engine.getValue(channel, "loop_out")) {
            //  engine.setValue(channel, "beatloop_activate", false);
            //  engine.setValue(channel, "loop_enabled", false);
            //  engine.setValue(channel, "loop_remove", true);

            //  engine.setValue(channel, "loop_out", false);

            //  engine.setValue(channel, "loop_in", true);
            //  return;
            // }
            // if (engine.getValue(channel, "loop_enabled")) {
            //  // engine.setValue(channel, "beatloop_activate", true);
            //  // engine.setValue(channel, "beatloop_activate", false);
            //  engine.setValue(channel, "loop_enabled", false);
            //  // engine.setValue(channel, "loop_remove", true);
            //  engine.setValue(channel, "loop_in", false);
            //  engine.setValue(channel, "loop_out", false);
            // } else
            // engine.setValue(channel, "loop_remove", true);
            // engine.setValue(channel, "loop_in", false);
            // engine.setValue(channel, "loop_out", false);
            // engine.setValue(channel, "reloop_toggle", false);
            // return;
            if (!engine.getValue(channel, "loop_in") && engine.getValue(channel, "loop_start_position") > 0) {
                engine.setValue(channel, "loop_remove", true);
                engine.setValue(channel, "loop_out", false);
                engine.setValue(channel, "loop_in", false);
                engine.setValue(channel, "loop_enabled", false)
                engine.setValue(channel, "loop_in", true);
                return;
            }
            // if (!engine.getValue(channel, "loop_enabled") && engine.getValue(channel, "loop_out") && engine.getValue(channel, "loop_in")) {
            //     engine.setValue(channel, "loop_remove", true);
            //     engine.setValue(channel, "loop_out", false);
            //     engine.setValue(channel, "loop_in", false);
            // }

            // if (engine.getValue(channel, "loop_enabled") && engine.getValue(channel, "loop_out") && engine.getValue(channel, "loop_in")) {
            //     engine.setValue(channel, "loop_remove", true);
            //     engine.setValue(channel, "loop_out", false);
            //     engine.setValue(channel, "loop_in", false);
            // } else
            if (!engine.getValue(channel, "loop_in")) {
                engine.setValue(channel, "loop_remove", true);
                engine.setValue(channel, "loop_out", false);
                engine.setValue(channel, "loop_in", true);
                engine.setValue(channel, "loop_enabled", true)
            //     engine.setValue(channel, "beatloop_activate", false);
            //     engine.setValue(channel, "beatlooproll_activate", false);
            }
            else {
                engine.setValue(channel, "loop_out", true);
            //  engine.setValue(channel, "beatloop_activate", true);
            }
        }
        */
        });
        // packet.addControl("buttons","b", 8,"B", 0x20, false, function(field) {
        //      if (field.value && (channel = twodeck())) {
        //          engine.setValue(channel, "beatlooproll_activate", true)
        //      }
        // });

        packet.addControl("buttons","arrow_down", 9,"B", 0x08, false, function(field) {
            if (channel = twodeck()) {
                if (field.value) {
                    engine.setValue(channel, "loop_halve", true);
                }
                return;
            }

            // I can do better than mixxx's provided autoRepeat
            timer_id = "buttons.arrow_down"
            if (that.timers[timer_id]) {
                engine.stopTimer(that.timers[timer_id]);
                that.timers[timer_id] = null;
                return;
            }
            that.timers[timer_id] = engine.beginTimer(100, function() {
                engine.setValue("[Library]","MoveDown", field.value);
                // engine.setValue("[Playlist]","SelectNextTrack", field.value);
            })
        });

        packet.addControl("buttons","arrow_right", 9,"B", 0x02, false, function(field) {
            modifiers = SteamDeck.controller.modifiers.modifiers;
            l = modifiers.l1 || modifiers.l5 || modifiers.l4
            r = modifiers.r1 || modifiers.r5 || modifiers.r4
            if (l) {
                engine.setValue("[Channel1]", "beatjump_forward", field.value);
                return;
            }
            if (r) {
                engine.setValue("[Channel2]", "beatjump_forward", field.value);
                return;
            }
            engine.setValue("[Channel2]","LoadSelectedTrack", field.value);
        });

        packet.addControl("buttons","arrow_left", 9,"B", 0x04, false,  function(field) {
            modifiers = SteamDeck.controller.modifiers.modifiers;
            l = modifiers.l1 || modifiers.l5 || modifiers.l4
            r = modifiers.r1 || modifiers.r5 || modifiers.r4
            if (l) {
                engine.setValue("[Channel1]", "beatjump_backward", field.value);
            }
            if (r) {
                engine.setValue("[Channel2]", "beatjump_backward", field.value);
            }
            if (!l && !r) {
                engine.setValue("[Channel1]","LoadSelectedTrack", field.value);
            }
        });


        volume_sidewidth = 24000
        scratch_natural_scroll = 1
        packet.addControl("rpad","touch", 10,"B", 0x10, false, function(field) {
            // r_pad_x = SteamDeck.packet.getField("hid", "r_pad_x").value
            // if (field.value && r_pad_x < volume_sidewidth) {
            //     engine.scratchEnable(2, 128*3, 45, 1.0/8, (1.0/8)/32);
            // } else {
            //     engine.scratchDisable(2);
            // }
        });
        packet.addControl("hid","r_pad_x", 20, "h", undefined, true, function(field) {
            if (field.value == 0 || field.value == field.delta) { // if just pressed down, unpressed val is 0
                return;
            }
            if (field.value < volume_sidewidth) {
                val = -field.delta / 200;
                // engine.scratchTick(2, val * scratch_natural_scroll);
                engine.setValue("[Channel2]", 'jog', val);
            }
        });
        packet.addControl("hid","r_pad_y", 22, "h", undefined, false, function(field) {
            val = (field.value / 55000) + 0.5;
            // val = val / 2.0 + 0.5
            channel = "[Channel2]"

            current_val = engine.getParameter(channel, "volume");
            if (SteamDeck.packet.getField("hid", "r_pad_x").value > volume_sidewidth && Math.abs(current_val - val) < 0.08) {
                engine.setParameter(channel, "volume", val);
        }
        });

        packet.addControl("lpad","touch", 10,"B", 0x08, false, function(field) {
            if (field.value == 0) {
                engine.scratchDisable(1);
                engine.setValue("[Channel1]", 'slip_enabled', false);
            }
            //l_pad_x = SteamDeck.packet.getField("hid", "l_pad_x").value
            //if (field.value && l_pad_x > -volume_sidewidth) {
            //    engine.scratchEnable(1, 128*3, 45, 1.0/8, (1.0/8)/32);
            //} else {
            //    engine.scratchDisable(1);
            //}
        });
        packet.addControl("lpad","press", 10,"B", 0x02, false, function(field) {
            if (field.value) {
            alpha = 1.0/2;
            beta = alpha/16;
            ramp = true;
            engine.scratchEnable(1, 128, 33, alpha, beta, ramp);
            engine.setValue("[Channel1]", 'slip_enabled', true);
            } else {
            // engine.setValue("[Channel1]", 'slip_enabled', false);
            }
        });
        packet.addControl("lpad","force", 56,"h", undefined, false, function(field) {
        // if (field.value == 0) {
        //     engine.scratchDisable(1);
        // }
        });
        packet.addControl("hid","l_pad_x", 16, "h", undefined, true, function(field) {
            if (field.value == 0 || field.value == field.delta) { // if just pressed down, unpressed val is 0
                return;
            }
            if (field.value > -volume_sidewidth) {
                val = -field.delta / 200;
                // if (SteamDeck.packet.getField("lpad", "touch").value != 0) {
                //     engine.scratchDisable(1);
                // }
                if (engine.isScratching(1)) {
                    // engine.scratchTick(2, val * scratch_natural_scroll);
                    engine.scratchTick(1, val * scratch_natural_scroll);
                } else {
                // engine.scratchTick(1, -1);
                    engine.setValue("[Channel1]", 'jog', val);
                }
            }
        });

        packet.addControl("hid","l_pad_y", 18, "h", undefined, false, function(field) {
            val = (field.value / 55000) + 0.5;
            // val = val / 2.0 + 0.5
            channel = "[Channel1]"
            current_val = engine.getParameter(channel, "volume");
            if (SteamDeck.packet.getField("hid", "l_pad_x").value < -volume_sidewidth && Math.abs(current_val - val) < 0.08)
                engine.setParameter(channel, "volume", val);
        });

        packet.addControl("modifiers","r5", 10,"B", 0x01);
        packet.addControl("modifiers","r4", 13,"B", 0x04);

        packet.addControl("modifiers","l5", 9,"B", 0x80);
        packet.addControl("modifiers","l4", 13,"B", 0x02);

        packet.addControl("modifiers","r1", 8,"B", 0x04);
        packet.addControl("modifiers","l1", 8,"B", 0x08);

        packet.addControl("modifiers","a", 8,"B", 0x80);

        // packet.addControl("hid","l_trigger_amount", 44, "h", undefined, false, function(field) {
        //     val = (field.value / 32767);
        //     modifiers = SteamDeck.controller.modifiers.modifiers;
        //     if (!modifiers.a) {
        //         engine.setParameter("[Channel1]", "volume", 1 - val);
        //     }
        // });
        // packet.addControl("hid","r_trigger_amount", 46, "h", undefined, false, function(field) {
        //     // console.m(Object.keys(field));
        //     val = (field.value / 32767);
        //     if (!modifiers.a) {
        //         engine.setParameter("[Channel2]", "volume", 1 - val);
        //     }
        // });

        // packet.addControl("hid","stick_y", 54, "h", undefined, false, this.test);
        // packet.setMinDelta("hid", "stick_y", 50);
        packet.addControl("hid","r_stick_x", 52, "h", undefined, false, function(field) {
            modifiers = SteamDeck.controller.modifiers.modifiers;
            val = ((field.value / 32767) / 2) + 0.5;
            console.log(modifiers)
            console.log(modifiers["r5"])
            // current_val = engine.getParameter(channel, "volume");
            // if (SteamDeck.packet.getField("hid", "r_pad_x").value > volume_sidewidth && Math.abs(current_val - val) < 0.08) {
            // console.m(Object.keys(SteamDeck.packet.getField("hid", "r_pad_x").value))
            channel = "[Channel2]"
            if (modifiers["r5"] && modifiers["r4"]) {
                filter = "filterMid";
            } else if (modifiers["r5"]) {
                filter = "filterLow";
            } else if (modifiers["r4"]) {
                filter = "filterHigh";
            } else {
                return;
            }
            currentVal = engine.getParameter(channel, filter)
            // if (!(SteamDeck.packet.lookupBit("buttons", "r_stick_touch").value || Math.abs(currentVal - val) < 0.28)) {
            // TODO: do something with l_stick_force
            if (!(Math.abs(currentVal - val) < 0.28) || ((Math.abs(currentVal - val) > 0.78) && !SteamDeck.packet.lookupBit("buttons", "r_stick_touch").value)) {
                return;
            }
            engine.setParameter(channel, filter, val);
        });

        packet.setMinDelta("hid", "r_stick_x", 100);

        packet.addControl("hid","l_stick_x", 48, "h", undefined, false, function(field) {
            modifiers = SteamDeck.controller.modifiers.modifiers;
            val = ((field.value / 32767) / 2) + 0.5;
            console.log(modifiers)
            console.log(modifiers["l5"])
            channel = "[Channel1]"
            if (modifiers["l5"] && modifiers["l4"]) {
                filter = "filterMid";
            } else if (modifiers["l5"]) {
                filter = "filterLow";
            } else if (modifiers["l4"]) {
                filter = "filterHigh";
            } else {
                return;
            }
            currentVal = engine.getParameter(channel, filter)
            // if (!(SteamDeck.packet.lookupBit("buttons", "r_stick_touch").value || Math.abs(currentVal - val) < 0.28)) {
            if (!(Math.abs(currentVal - val) < 0.28) || ((Math.abs(currentVal - val) > 0.78) && !SteamDeck.packet.lookupBit("buttons", "l_stick_touch").value)) {
                return;
            }
            engine.setParameter(channel, filter, val);
        });

        packet.setMinDelta("hid", "l_stick_x", 100);

        this.controller.registerInputPacket(packet)

        // packet = new HIDPacket("writeregister", 0x87);
        // packet.addControl("register","length",0,"B");
        // packet.addControl("register","register",1,"B");
        // packet.addControl("register","value",2,"B");
        // packet.addControl("register","padding",62,"B");
        // this.controller.registerOutputPacket(packet);
        function writeRegister(reg, val) {
            // this.controller.setOutput("register", "length", val.length + 1);
            // this.controller.setOutput("register", "register", reg);
            // this.controller.setOutput("register", "value", val);
            // this.controller.getOutputPacket("writeregister").send(true);
            const data = new Array();
            for (var i = 0; i < 63; i++) data[i] = 0;
            data[0] = val.length + 1
            data[1] = reg
            val.forEach(function(v, i) {
                data[i + 2] = v;
            })
            // controller.sendOutputReport(0x87, data)
            controller.send(data, data.length, 0x87)
        }

        packet = new HIDPacket("defaultmouse", 0x8e);
        packet.length = 64;
        packet.addControl("register","padding",62,"B");
        this.controller.registerOutputPacket(packet);

        packet = new HIDPacket("defaultmappings", 0x85);
        packet.length = 64;
        packet.addControl("register","padding",62,"B");
        this.controller.registerOutputPacket(packet);

        packet = new HIDPacket("clearmappings", 0x81);
        packet.length = 63;
        // packet.addControl("register","padding",62,"B");
        this.controller.registerOutputPacket(packet);

        schedule = (ms, func) => {
            let timer = engine.beginTimer(ms, () => {
                func()
                engine.stopTimer(timer);
            })
        }

        // if the controllers don't get this periodically, lizard brain takes over
        engine.beginTimer(2000, () => {
            this.controller.getOutputPacket("clearmappings").send(true);

            schedule(200, () => writeRegister(0x30, [0x00, 0x00, 0x07, 0x07, 0x00, 0x07, 0x07, 0x00, 0x31, 0x02, 0x00, 0x52, 0x03, 0x00]))
            schedule(300, () => writeRegister(0x18, [0x00, 0x00, 0x2e, 0x00, 0x00, 0x34, 0xff, 0xff, 0x35, 0xff, 0xff, 0x2e, 0x00, 0x00]));
            schedule(400, () => writeRegister(0x34, [0xff, 0xff, 0x35, 0xff, 0xff]));
            schedule(500, () => writeRegister(0x2d, [0x64, 0x00]));
            schedule(600, () => writeRegister(0x32, [0x84, 0x03]));
            schedule(700, () => writeRegister(0x2e, [0x00, 0x00, 0x2e, 0x00, 0x00]));

            // this.controller.setOutput("mode","mode", 2);
            // this.controller.getOutputPacket("setmode").send(true);
            // writeRegister(0x08, [0x07, 0x00]); // SETTING_DECK_LPAD_MODE
            // writeRegister(0x07, [0x07, 0x00]); // SETTING_DECK_RPAD_MODE
            // writeRegister(0x34, [0xff, 0xff]);
            // writeRegister(0x35, [0xff, 0xff]);
            writeRegister(0x09, [0x00, 0x00]);
            console.m('clear');
        });

        packet = new HIDPacket("setmode", 0x8d);
        packet.addControl("mode","mode",0,"B");
        // packet.addOutput("mode","padding",62,"B");
        packet.length = 63;
        this.controller.registerOutputPacket(packet);

        this.controller.setOutput("mode","mode", 2);
        this.controller.getOutputPacket("setmode").send(true);
    },

    // Mandatory function for mixxx controllers
    shutdown: function() {
        console.m('shutdown');
        // this.controller.getOutputPacket("defaultmouse").send();
        // this.controller.getOutputPacket("defaultmappings").send();
        this.controller.close();
    },

    // Mandatory function to receive anything from HID
    incomingData: function(data, length) {
        this.controller.parsePacket(data, length);
    },
}
