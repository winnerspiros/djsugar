let JOY_CLOCK = 0;

const JOY_RIGHT = {
  PLUS: false,
  Y: false,
  X: false,
  B: false,
  A: false,
  HOME: false,
  ZR: false,
  R: false,
  ZL: false,
  L: false,
  SR: false,
  SL: false,
  JOYSTICK: {
    x: 0,
    y: 0,
    raw_x: 0,
    raw_y: 0,
    button: false,
  },
  LAST_STATE: {
    PLUS: false,
    Y: false,
    X: false,
    B: false,
    A: false,
    HOME: false,
    ZR: false,
    R: false,
    JOYSTICK_BUTTON: false,
  },
};

const JOY_LEFT = {
  MINUS: false,
  UP: false,
  DOWN: false,
  LEFT: false,
  RIGHT: false,
  CAPTURE: false,
  ZL: false,
  L: false,
  A: false,
  B: false,
  JOYSTICK: {
    x: 0,
    y: 0,
    raw_x: 0,
    raw_y: 0,
    button: false,
  },
  LAST_STATE: {
    MINUS: false,
    UP: false,
    DOWN: false,
    LEFT: false,
    RIGHT: false,
    CAPTURE: false,
    ZL: false,
    L: false,
    JOYSTICK_BUTTON: false,
  },
};

const GYROSCOPE = {
  x: 0,
  y: 0,
  z: 0,
};

Switch = {
  init(id) {
    this.controller = new HIDController();
    this.id = id;
  },
  calibration: {
    right_x: { samples: [], center: null, calibrated: false },
    right_y: { samples: [], center: null, calibrated: false },
    left_x: { samples: [], center: null, calibrated: false },
    left_y: { samples: [], center: null, calibrated: false },
    maxSamples: 50,
    gyroX: {
      samples: [],
      center: null,
      calibrated: false,
    },
    gyroY: {
      samples: [],
      center: null,
      calibrated: false,
    },
    gyroZ: {
      samples: [],
      center: null,
      calibrated: false,
    },
  },
};

function calibrateJoystickRight() {
  // calibrate joystick right X
  if (!Switch.calibration.right_x.calibrated) {
    Switch.calibration.right_x.samples.push(JOY_RIGHT.JOYSTICK.raw_x);

    if (
      Switch.calibration.right_x.samples.length >= Switch.calibration.maxSamples
    ) {
      const sum = Switch.calibration.right_x.samples.reduce((a, b) => a + b, 0);
      Switch.calibration.right_x.center =
        sum / Switch.calibration.right_x.samples.length;
      Switch.calibration.right_x.calibrated = true;
      print(
        `[JOYCON] Right joystick X calibrated at ${Switch.calibration.right_x.center}`
      );
    }
  }

  // calibrate joystick right Y
  if (!Switch.calibration.right_y.calibrated) {
    Switch.calibration.right_y.samples.push(JOY_RIGHT.JOYSTICK.raw_y);

    if (
      Switch.calibration.right_y.samples.length >= Switch.calibration.maxSamples
    ) {
      const sum = Switch.calibration.right_y.samples.reduce((a, b) => a + b, 0);
      Switch.calibration.right_y.center =
        sum / Switch.calibration.right_y.samples.length;
      Switch.calibration.right_y.calibrated = true;
      print(
        `[JOYCON] Right joystick Y calibrated at ${Switch.calibration.right_y.center}`
      );
    }
  }
}

function handleJoyRight() {
  if (Switch.id.indexOf("R") < 0) return;
  calibrateJoystickRight();

  if (JOY_RIGHT.PLUS && !JOY_RIGHT.LAST_STATE.PLUS) {
    engine.setValue(
      "[Channel2]",
      "play",
      !engine.getValue("[Channel2]", "play")
    );
  }

  if (!JOY_RIGHT.A && JOY_RIGHT.ZR && !JOY_RIGHT.LAST_STATE.ZR) {
    engine.setValue("[Channel2]", "LoadSelectedTrack", 1);
  } else if (JOY_RIGHT.A && JOY_RIGHT.ZR && !JOY_RIGHT.LAST_STATE.ZR) {
    engine.setValue("[Channel2]", "hotcue_1_activate", 1);
    engine.setValue("[Channel2]", "hotcue_1_activate", 0);
  }

  if (JOY_RIGHT.HOME && !JOY_RIGHT.LAST_STATE.HOME) {
    engine.setValue("[Channel2]", "pfl", !engine.getValue("[Channel2]", "pfl"));
  }

  if (!JOY_RIGHT.A && JOY_RIGHT.R && !JOY_RIGHT.LAST_STATE.R) {
    const beatloop = engine.getValue("[Channel2]", "beatlooproll_activate");

    engine.setValue("[Channel2]", "beatlooproll_activate", !beatloop);
  } else if (JOY_RIGHT.A && JOY_RIGHT.R && !JOY_RIGHT.LAST_STATE.R) {
    engine.setValue("[Channel2]", "hotcue_2_activate", 1);
    engine.setValue("[Channel2]", "hotcue_2_activate", 0);
  }

  if (!JOY_RIGHT.A && JOY_RIGHT.SL && !JOY_RIGHT.LAST_STATE.SL) {
    engine.setValue("[Channel2]", "loop_halve", 1);
  } else if (JOY_RIGHT.A && JOY_RIGHT.SL && !JOY_RIGHT.LAST_STATE.SL) {
    engine.setValue("[Channel2]", "hotcue_3_activate", 1);
    engine.setValue("[Channel2]", "hotcue_3_activate", 0);
  }

  if (!JOY_RIGHT.A && JOY_RIGHT.SR && !JOY_RIGHT.LAST_STATE.SR) {
    engine.setValue("[Channel2]", "loop_double", 1);
  } else if (JOY_RIGHT.A && JOY_RIGHT.SR && !JOY_RIGHT.LAST_STATE.SR) {
    engine.setValue("[Channel2]", "hotcue_4_activate", 1);
    engine.setValue("[Channel2]", "hotcue_4_activate", 0);
  }

  if (JOY_RIGHT.JOYSTICK.button && !JOY_RIGHT.LAST_STATE.JOYSTICK_BUTTON) {
    engine.setValue("[Channel2]", "sync_enabled", 1);
    engine.setValue("[Channel2]", "sync_enabled", 0);
  }

  if (
    Switch.calibration.right_x.calibrated &&
    JOY_LEFT.JOYSTICK.x > 0.5 &&
    JOY_LEFT.JOYSTICK.x <= 0.75
  ) {
    engine.setValue("[Channel1]", "beatjump", 0.125);
  }
  if (Switch.calibration.right_x.calibrated && JOY_LEFT.JOYSTICK.x > 0.75) {
    engine.setValue("[Channel1]", "beatjump", 0.25);
  }

  if (
    Switch.calibration.right_x.calibrated &&
    JOY_LEFT.JOYSTICK.x < -0.5 &&
    JOY_LEFT.JOYSTICK.x >= -0.75
  ) {
    engine.setValue("[Channel1]", "beatjump", -0.125);
  }
  if (Switch.calibration.right_x.calibrated && JOY_LEFT.JOYSTICK.x < -0.75) {
    engine.setValue("[Channel1]", "beatjump", -0.25);
  }

  if (
    Switch.calibration.right_x.calibrated &&
    JOY_LEFT.JOYSTICK.y > 0.5 &&
    JOY_LEFT.JOYSTICK.y < 0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel1]", "rate_up_small", 50);
  }

  if (Switch.calibration.right_y.calibrated && JOY_LEFT.JOYSTICK.y > 0.75) {
    script.triggerControl("[Channel1]", "rate_up_small", 50);
  }

  if (
    Switch.calibration.right_y.calibrated &&
    JOY_LEFT.JOYSTICK.y < -0.5 &&
    JOY_LEFT.JOYSTICK.y < -0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel1]", "rate_down_small", 50);
  }

  if (Switch.calibration.right_y.calibrated && JOY_LEFT.JOYSTICK.y < -0.75) {
    script.triggerControl("[Channel1]", "rate_down_small", 50);
  }

  if (
    Switch.calibration.right_x.calibrated &&
    JOY_RIGHT.JOYSTICK.x > 0.5 &&
    JOY_RIGHT.JOYSTICK.x <= 0.75
  ) {
    engine.setValue("[Channel2]", "beatjump", 0.125);
  }
  if (Switch.calibration.right_x.calibrated && JOY_RIGHT.JOYSTICK.x > 0.75) {
    engine.setValue("[Channel2]", "beatjump", 0.25);
  }

  if (
    Switch.calibration.right_x.calibrated &&
    JOY_RIGHT.JOYSTICK.x < -0.5 &&
    JOY_RIGHT.JOYSTICK.x >= -0.75
  ) {
    engine.setValue("[Channel2]", "beatjump", -0.125);
  }
  if (Switch.calibration.right_x.calibrated && JOY_RIGHT.JOYSTICK.x < -0.75) {
    engine.setValue("[Channel2]", "beatjump", -0.25);
  }

  if (
    Switch.calibration.right_y.calibrated &&
    JOY_RIGHT.JOYSTICK.y > 0.5 &&
    JOY_RIGHT.JOYSTICK.y < 0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel2]", "rate_up_small", 50);
  }

  if (Switch.calibration.right_y.calibrated && JOY_RIGHT.JOYSTICK.y > 0.75) {
    script.triggerControl("[Channel2]", "rate_up_small", 50);
  }

  if (
    Switch.calibration.right_y.calibrated &&
    JOY_RIGHT.JOYSTICK.y < -0.5 &&
    JOY_RIGHT.JOYSTICK.y < -0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel2]", "rate_down_small", 50);
  }

  if (Switch.calibration.right_y.calibrated && JOY_RIGHT.JOYSTICK.y < -0.75) {
    script.triggerControl("[Channel2]", "rate_down_small", 50);
  }

  if (JOY_RIGHT.A) {
    engine.setValue("[Sampler1]", "waveform_zoom", 1.1);
  } else {
    engine.setValue("[Sampler1]", "waveform_zoom", 1);
  }

  if (JOY_RIGHT.B) {
    engine.setValue("[Sampler2]", "waveform_zoom", 1.1);
  } else {
    engine.setValue("[Sampler2]", "waveform_zoom", 1);
  }

  JOY_RIGHT.LAST_STATE.PLUS = JOY_RIGHT.PLUS;
  JOY_RIGHT.LAST_STATE.HOME = JOY_RIGHT.HOME;
  JOY_RIGHT.LAST_STATE.ZR = JOY_RIGHT.ZR;
  JOY_RIGHT.LAST_STATE.R = JOY_RIGHT.R;
  JOY_RIGHT.LAST_STATE.SR = JOY_RIGHT.SR;
  JOY_RIGHT.LAST_STATE.SL = JOY_RIGHT.SL;
  JOY_RIGHT.LAST_STATE.JOYSTICK_BUTTON = JOY_RIGHT.JOYSTICK.button;
  JOY_RIGHT.LAST_STATE.A = JOY_RIGHT.A;
  JOY_RIGHT.LAST_STATE.B = JOY_RIGHT.B;
}

function calibrateJoystickLeft() {
  // calibrate joystick left X
  if (!Switch.calibration.left_x.calibrated) {
    Switch.calibration.left_x.samples.push(JOY_LEFT.JOYSTICK.raw_x);

    if (
      Switch.calibration.left_x.samples.length >= Switch.calibration.maxSamples
    ) {
      const sum = Switch.calibration.left_x.samples.reduce((a, b) => a + b, 0);
      Switch.calibration.left_x.center =
        sum / Switch.calibration.left_x.samples.length;
      Switch.calibration.left_x.calibrated = true;
      print(
        `[JOYCON] Left joystick X calibrated at  ${Switch.calibration.left_x.center}`
      );
    }
  }

  // calibrate joystick left Y
  if (!Switch.calibration.left_y.calibrated) {
    Switch.calibration.left_y.samples.push(JOY_LEFT.JOYSTICK.raw_y);

    if (
      Switch.calibration.left_y.samples.length >= Switch.calibration.maxSamples
    ) {
      const sum = Switch.calibration.left_y.samples.reduce((a, b) => a + b, 0);
      Switch.calibration.left_y.center =
        sum / Switch.calibration.left_y.samples.length;
      Switch.calibration.left_y.calibrated = true;
      print(
        `[JOYCON] Left joystick Y calibrated at  ${Switch.calibration.left_y.center}`
      );
    }
  }
}

function handleJoyLeft() {
  if (Switch.id.indexOf("L") < 0) return;
  calibrateJoystickLeft();

  if (JOY_LEFT.MINUS && !JOY_LEFT.LAST_STATE.MINUS) {
    engine.setValue(
      "[Channel1]",
      "play",
      !engine.getValue("[Channel1]", "play")
    );
  }

  if (!JOY_LEFT.A && JOY_LEFT.ZL && !JOY_LEFT.LAST_STATE.ZL) {
    engine.setValue("[Channel1]", "LoadSelectedTrack", 1);
  } else if (JOY_LEFT.A && JOY_LEFT.ZL && !JOY_LEFT.LAST_STATE.ZL) {
    engine.setValue("[Channel1]", "hotcue_1_activate", 1);
    engine.setValue("[Channel1]", "hotcue_1_activate", 0);
  }

  if (!JOY_LEFT.A && JOY_LEFT.CAPTURE && !JOY_LEFT.LAST_STATE.CAPTURE) {
    engine.setValue("[Channel1]", "pfl", !engine.getValue("[Channel1]", "pfl"));
  }

  if (JOY_LEFT.UP && !JOY_LEFT.LAST_STATE.UP) {
    engine.setValue("[Library]", "MoveUp", 1);
  }

  if (JOY_LEFT.DOWN && !JOY_LEFT.LAST_STATE.DOWN) {
    engine.setValue("[Library]", "MoveDown", 1);
  }

  if (JOY_LEFT.LEFT && !JOY_LEFT.LAST_STATE.LEFT && JOY_CLOCK % 4 == 1) {
    engine.setValue("[Master]", "crossfader_down_small", 1);
  }

  if (JOY_LEFT.RIGHT && !JOY_LEFT.LAST_STATE.RIGHT && JOY_CLOCK % 4 == 1) {
    engine.setValue("[Master]", "crossfader_up_small", 1);
  }

  if (!JOY_LEFT.A && JOY_LEFT.L && !JOY_LEFT.LAST_STATE.L) {
    const beatloop = engine.getValue("[Channel1]", "beatlooproll_activate");

    engine.setValue("[Channel1]", "beatlooproll_activate", !beatloop);
  } else if (JOY_LEFT.A && JOY_LEFT.L && !JOY_LEFT.LAST_STATE.L) {
    engine.setValue("[Channel1]", "hotcue_2_activate", 1);
    engine.setValue("[Channel1]", "hotcue_2_activate", 0);
  }

  if (!JOY_LEFT.A && JOY_LEFT.SR && !JOY_LEFT.LAST_STATE.SR) {
    engine.setValue("[Channel1]", "loop_halve", 1);
  } else if (JOY_LEFT.A && JOY_LEFT.SR && !JOY_LEFT.LAST_STATE.SR) {
    engine.setValue("[Channel1]", "hotcue_3_activate", 1);
    engine.setValue("[Channel1]", "hotcue_3_activate", 0);
  }

  if (!JOY_LEFT.A && JOY_LEFT.SL && !JOY_LEFT.LAST_STATE.SL) {
    engine.setValue("[Channel1]", "loop_double", 1);
  } else if (JOY_LEFT.A && JOY_LEFT.SL && !JOY_LEFT.LAST_STATE.SL) {
    engine.setValue("[Channel1]", "hotcue_4_activate", 1);
    engine.setValue("[Channel1]", "hotcue_4_activate", 0);
  }

  if (JOY_LEFT.JOYSTICK.button && !JOY_LEFT.LAST_STATE.JOYSTICK_BUTTON) {
    engine.setValue("[Channel1]", "sync_enabled", 1);
    engine.setValue("[Channel1]", "sync_enabled", 0);
  }

  if (
    Switch.calibration.left_x.calibrated &&
    JOY_LEFT.JOYSTICK.x > 0.5 &&
    JOY_LEFT.JOYSTICK.x <= 0.75
  ) {
    engine.setValue("[Channel1]", "beatjump", 0.125);
  }
  if (Switch.calibration.left_x.calibrated && JOY_LEFT.JOYSTICK.x > 0.75) {
    engine.setValue("[Channel1]", "beatjump", 0.25);
  }

  if (
    Switch.calibration.left_x.calibrated &&
    JOY_LEFT.JOYSTICK.x < -0.5 &&
    JOY_LEFT.JOYSTICK.x >= -0.75
  ) {
    engine.setValue("[Channel1]", "beatjump", -0.125);
  }
  if (Switch.calibration.left_x.calibrated && JOY_LEFT.JOYSTICK.x < -0.75) {
    engine.setValue("[Channel1]", "beatjump", -0.25);
  }

  if (
    Switch.calibration.left_y.calibrated &&
    JOY_LEFT.JOYSTICK.y > 0.5 &&
    JOY_LEFT.JOYSTICK.y < 0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel1]", "rate_up_small", 50);
  }

  if (Switch.calibration.left_y.calibrated && JOY_LEFT.JOYSTICK.y > 0.75) {
    script.triggerControl("[Channel1]", "rate_up_small", 50);
  }

  if (
    Switch.calibration.left_y.calibrated &&
    JOY_LEFT.JOYSTICK.y < -0.5 &&
    JOY_LEFT.JOYSTICK.y < -0.75 &&
    JOY_CLOCK % 4 == 1
  ) {
    script.triggerControl("[Channel1]", "rate_down_small", 50);
  }

  if (Switch.calibration.left_y.calibrated && JOY_LEFT.JOYSTICK.y < -0.75) {
    script.triggerControl("[Channel1]", "rate_down_small", 50);
  }

  JOY_LEFT.LAST_STATE.MINUS = JOY_LEFT.MINUS;
  JOY_LEFT.LAST_STATE.ZL = JOY_LEFT.ZL;
  JOY_LEFT.LAST_STATE.CAPTURE = JOY_LEFT.CAPTURE;
  JOY_LEFT.LAST_STATE.L = JOY_LEFT.L;
  JOY_LEFT.LAST_STATE.UP = JOY_LEFT.UP;
  JOY_LEFT.LAST_STATE.DOWN = JOY_LEFT.DOWN;
  JOY_LEFT.LAST_STATE.SR = JOY_LEFT.SR;
  JOY_LEFT.LAST_STATE.SL = JOY_LEFT.SL;
  JOY_LEFT.LAST_STATE.JOYSTICK_BUTTON = JOY_LEFT.JOYSTICK.button;
}

let gyroCalibrating = true;
let gyroSamples = [];
let gyroCenter = 0;
const maxGyroValue = 8000; // You can tweak this

function calibrateGyro(rawGyro) {
  if (gyroSamples.length < 100) {
    gyroSamples.push(rawGyro);
    return 0; // wait
  } else if (gyroCalibrating) {
    const sum = gyroSamples.reduce((a, b) => a + b, 0);
    gyroCenter = sum / gyroSamples.length;
    gyroCalibrating = false;
    console.log(`[CALIBRATED] Gyro center: ${gyroCenter}`);
  }

  return rawGyro - gyroCenter;
}

function getNormalizedGyro(data) {
  const rawGyroX = int16LE(data[18], data[19]);
  const centered = calibrateGyro(rawGyroX);
  const normalized = Math.max(-1, Math.min(1, centered / maxGyroValue));
  return normalized;
}

function handleGyro() {
  if (Switch.id.indexOf("R") < 0) return;

  // calibrate gyro on X
  if (!Switch.calibration.gyroX.calibrated) {
    Switch.calibration.gyroX.samples.push(GYROSCOPE.raw_x);

    if (
      Switch.calibration.gyroX.samples.length >= Switch.calibration.maxSamples
    ) {
      const sum = Switch.calibration.gyroX.samples.reduce((a, b) => a + b, 0);
      Switch.calibration.gyroX.center =
        sum / Switch.calibration.gyroX.samples.length;
      Switch.calibration.gyroX.calibrated = true;
      print(
        `[JOYCON] Gyroscope X calibrated at raw ${Switch.calibration.gyroX.center}`
      );
    }
  }
}

let current_angle = 0;

Switch.incomingData = function (data) {
  JOY_RIGHT.Y = (data[3] & (1 << 0)) != 0;
  JOY_RIGHT.X = (data[3] & (1 << 1)) != 0;
  JOY_RIGHT.B = (data[3] & (1 << 2)) != 0;
  JOY_RIGHT.A = (data[3] & (1 << 3)) != 0;

  JOY_RIGHT.R = (data[3] & (1 << 6)) != 0;
  JOY_RIGHT.ZR = (data[3] & (1 << 7)) != 0;

  JOY_RIGHT.SL = (data[3] & 0x10) != 0;
  JOY_RIGHT.SR = (data[3] & 0x20) != 0;

  JOY_RIGHT.PLUS = (data[4] & (1 << 1)) != 0;
  JOY_RIGHT.HOME = (data[4] & (1 << 4)) != 0;

  JOY_LEFT.MINUS = (data[4] & (1 << 0)) != 0;
  JOY_LEFT.CAPTURE = (data[4] & 0x20) != 0;

  JOY_LEFT.DOWN = (data[5] & (1 << 0)) != 0;
  JOY_LEFT.UP = (data[5] & (1 << 1)) != 0;

  JOY_LEFT.RIGHT = (data[5] & (1 << 2)) != 0;
  JOY_LEFT.LEFT = (data[5] & (1 << 3)) != 0;
  JOY_LEFT.SL = (data[5] & (1 << 4)) != 0;
  JOY_LEFT.SR = (data[5] & (1 << 5)) != 0;
  JOY_LEFT.L = (data[5] & (1 << 6)) != 0;
  JOY_LEFT.ZL = (data[5] & (1 << 7)) != 0;

  JOY_LEFT.JOYSTICK.button = (data[4] & (1 << 3)) !== 0;
  JOY_RIGHT.JOYSTICK.button = (data[4] & (1 << 2)) !== 0;

  // Left stick
  let leftX = data[6] | ((data[7] & 0x0f) << 8);
  const left_offsetX = leftX - Switch.calibration.left_x.center;

  const leftY = ((data[7] & 0xf0) >> 4) | (data[8] << 4);
  const left_offsetY = leftY - Switch.calibration.left_y.center;

  // Right stick
  let rightX = data[9] | ((data[10] & 0x0f) << 8);
  const right_offsetX = rightX - Switch.calibration.right_x.center;

  let rightY = ((data[10] & 0xf0) >> 4) | (data[11] << 4);
  const right_offsetY = rightY - Switch.calibration.right_y.center;

  JOY_LEFT.JOYSTICK.raw_x = leftX;
  JOY_LEFT.JOYSTICK.raw_y = leftY;

  JOY_RIGHT.JOYSTICK.raw_x = rightX;
  JOY_RIGHT.JOYSTICK.raw_y = rightY;

  // const normLeftX = (leftX - 2048) / 2048; // ~centered at 0
  let normLeftX = left_offsetX / 900;
  if (Math.abs(normLeftX) < 0.05) normLeftX = 0;
  normLeftX = Math.max(-1, Math.min(1, normLeftX));

  let normLeftY = left_offsetY / 900;
  if (Math.abs(normLeftY) < 0.05) normLeftY = 0;
  normLeftY = Math.max(-1, Math.min(1, normLeftY));

  let normRightX = right_offsetX / 900;
  if (Math.abs(normRightX) < 0.05) normRightX = 0;
  normRightX = Math.max(-1, Math.min(1, normRightX));

  let normRightY = right_offsetY / 900;
  if (Math.abs(normRightY) < 0.05) normRightY = 0;
  normRightY = Math.max(-1, Math.min(1, normRightY));

  JOY_LEFT.JOYSTICK.x = normLeftX;
  JOY_LEFT.JOYSTICK.y = normLeftY;

  JOY_RIGHT.JOYSTICK.x = normRightX;
  JOY_RIGHT.JOYSTICK.y = normRightY;

  JOY_CLOCK = data[1];

  // obscure setting data from right to left control
  JOY_LEFT.A = engine.getValue("[Sampler1]", "waveform_zoom") == 1.1;
  JOY_LEFT.B = engine.getValue("[Sampler2]", "waveform_zoom") == 1.1;

  handleJoyRight();
  handleJoyLeft();
};
