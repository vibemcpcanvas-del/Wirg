import json
import random
import threading
import time
import math
import platform
import ctypes
import tkinter as tk
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path

import torch
import torch.nn as nn
import torch.optim as optim

from pynput import keyboard, mouse
from pynput.keyboard import Controller, Key

# =====================================================================
# 1. 글로벌 하이퍼파라미터 및 환경 설정
# =====================================================================
LEARN_SAVE_PATH = Path('adaptive_runner_dqn_v4_1_online.pth') 

NOISE_KEYS = ['4', '2', 'e', 'w', 'a', 't', Key.page_down, 'f', 'g']
TELEPORT_KEY = Key.up
BATTERY_KEY = 'd'
SNACK_KEY = 'd'
REST_KEY = 'w'
SHOWBOAT_KEY = 'q'
TURN_BACK_KEY = 's'
TURN_LEFT_KEY = Key.left
TURN_RIGHT_KEY = Key.right

ACTIONS = ['NOISE', 'WAIT', 'TELEPORT', 'BATTERY', 'SNACK', 'REST', 'SHOWBOAT', 'TURN_BACK', 'TURN_LEFT', 'TURN_RIGHT']
ACTION_TO_IDX = {a: i for i, a in enumerate(ACTIONS)}

kb_controller = Controller()

# =====================================================================
# 2. 시계열(Time-Series) 센서 및 차원 설정
# =====================================================================
TIME_STEPS = 20
TICK_RATE = 0.1

SCREEN_WIDTH = 1920
SCREEN_HEIGHT = 1080

TRACKED_VK_CODES = [0x57, 0x41, 0x53, 0x44, 0x51, 0x45, 0x52, 0x46, 0x10, 0x20, 0x0D]

KEYBOARD_DIM = len(TRACKED_VK_CODES)
MOUSE_DIM = 4                         
OS_META_DIM = 2                       
TOTAL_TIME_DIM = KEYBOARD_DIM + MOUSE_DIM + OS_META_DIM

currently_pressed_vks = set()
kb_lock = threading.Lock()

mouse_accum_dx = 0.0
mouse_accum_dy = 0.0
last_mouse_x, last_mouse_y = None, None
mouse_lock = threading.Lock()
mouse_clicks = {'left': False, 'right': False}


# =====================================================================
# 3. 게임 환경 (End-to-End Raw Vector Stream Binding)
# =====================================================================
@dataclass
class RunnerGameState:
    raw_vec_buffer: list = field(default_factory=lambda: [0.0] * 14)
    score: float = 0.0
    risk_score: float = 0.0
    post_delay_until: float = 0.0
    last_reason: str = 'idle'
    last_tick_time: float = field(default_factory=time.perf_counter)


class GameEnv:
    def __init__(self):
        self.lock = threading.Lock()
        self.reset()

    def reset(self):
        with self.lock:
            self.state = RunnerGameState()

    def update_raw_state(self, raw_14d_array: list):
        with self.lock:
            if len(raw_14d_array) == 14:
                self.state.raw_vec_buffer = list(raw_14d_array)

    def sync_after_human(self, elapsed, now):
        with self.lock:
            s = self.state
            s.post_delay_until = now + 0.5
            s.last_tick_time = time.perf_counter()
            s.last_reason = 'Hand-off: AI Control Resumed'

    def tick(self, now):
        with self.lock:
            s = self.state
            s.score += 0.1 
            s.risk_score = max(0.0, s.risk_score - 0.05)

    def get_state_vector(self):
        with self.lock:
            return torch.FloatTensor(self.state.raw_vec_buffer)

    def execute_action_internally(self, action_name, now):
        global simulating
        with self.lock:
            s = self.state
            try:
                simulating = True
                
                if action_name == 'TELEPORT': kb_controller.tap(TELEPORT_KEY)
                elif action_name == 'BATTERY': kb_controller.tap(BATTERY_KEY)
                elif action_name == 'NOISE': kb_controller.tap(random.choice(NOISE_KEYS))
                elif action_name == 'SNACK': kb_controller.tap(SNACK_KEY)
                elif action_name == 'REST': kb_controller.tap(REST_KEY)
                elif action_name == 'SHOWBOAT': kb_controller.tap(SHOWBOAT_KEY)
                elif action_name == 'TURN_BACK': kb_controller.tap(TURN_BACK_KEY)
                elif action_name == 'TURN_LEFT': kb_controller.tap(TURN_LEFT_KEY)
                elif action_name == 'TURN_RIGHT': kb_controller.tap(TURN_RIGHT_KEY)
                elif action_name == 'WAIT': pass
                
                time.sleep(0.02)
                s.post_delay_until = now + 0.35 
                s.last_reason = f"Act: {action_name}"
            except Exception as e:
                s.last_reason = f"Err: {e}"
            finally:
                simulating = False


# =====================================================================
# 4. 인공신경망 & 실시간 온라인 에이전트
# =====================================================================
class DualStreamFusionNet(nn.Module):
    def __init__(self, state_dim=14, action_dim=10, time_series_dim=17):
        super(DualStreamFusionNet, self).__init__()
          
        self.state_brain = nn.Sequential(
            nn.Linear(state_dim, 64),
            nn.ReLU(),
            nn.Linear(64, 64),
            nn.ReLU()
        )
          
        self.time_brain = nn.LSTM(input_size=time_series_dim, hidden_size=64, batch_first=True)
          
        self.fusion_head = nn.Sequential(
            nn.Linear(64 + 64, 128),
            nn.ReLU(),
            nn.Linear(128, action_dim) 
        )

    def forward(self, state_vec, time_series_mat):
        state_feat = self.state_brain(state_vec)
        _, (hidden, _) = self.time_brain(time_series_mat)
        time_feat = hidden.squeeze(0)
        fused = torch.cat((state_feat, time_feat), dim=-1)
        q_values = self.fusion_head(fused)
        return q_values


class DualStreamOnlineAgent:
    def __init__(self, env):
        self.env = env
        self.state_dim = 14
        self.action_dim = 10
        self.time_series_dim = TOTAL_TIME_DIM
        self.time_steps = TIME_STEPS
          
        self.q_net = DualStreamFusionNet(self.state_dim, self.action_dim, self.time_series_dim)
        self.target_net = DualStreamFusionNet(self.state_dim, self.action_dim, self.time_series_dim)
        self.target_net.load_state_dict(self.q_net.state_dict())
        self.target_net.eval()
          
        self.optimizer = optim.Adam(self.q_net.parameters(), lr=0.0001)
          
        self.gamma = 0.95
        self.epsilon = 0.99
        self.epsilon_min = 0.05
        self.epsilon_decay = 0.99995
        self.update_steps = 0
          
        self.time_series_buffer = deque(maxlen=self.time_steps)
        for _ in range(self.time_steps):
            self.time_series_buffer.append([0.0] * self.time_series_dim)
            
        self.load_model()

    def get_current_time_series_tensor(self):
        return torch.FloatTensor(list(self.time_series_buffer))

    def choose_action(self, state_vec, time_series_tensor):
        if random.random() < self.epsilon:
            return random.choice(range(self.action_dim))
              
        with torch.no_grad():
            q_values = self.q_net(state_vec.unsqueeze(0), time_series_tensor.unsqueeze(0)).squeeze(0)
            return torch.argmax(q_values).item()

    def online_learn(self, state, time_series, action_idx, reward, next_state, next_time_series):
        curr_q = self.q_net(state.unsqueeze(0), time_series.unsqueeze(0))[:, action_idx]
        with torch.no_grad():
            next_q = self.target_net(next_state.unsqueeze(0), next_time_series.unsqueeze(0)).max(1)[0]
            target_q = reward + self.gamma * next_q
              
        loss = nn.SmoothL1Loss()(curr_q, target_q)
        
        self.optimizer.zero_grad()
        loss.backward()
        nn.utils.clip_grad_norm_(self.q_net.parameters(), max_norm=1.0)
        self.optimizer.step()
          
        self.epsilon = max(self.epsilon_min, self.epsilon * self.epsilon_decay)
        self.update_steps += 1
        
        if self.update_steps % 500 == 0:
            self.target_net.load_state_dict(self.q_net.state_dict())

    def save_model(self):
        torch.save(self.q_net.state_dict(), LEARN_SAVE_PATH)
          
    def load_model(self):
        if LEARN_SAVE_PATH.exists():
            try:
                self.q_net.load_state_dict(torch.load(LEARN_SAVE_PATH))
                self.target_net.load_state_dict(self.q_net.state_dict())
                self.epsilon = self.epsilon_min 
            except Exception as e:
                pass


# =====================================================================
# 5. OS 센서 및 시계열(Time-Series) 관찰자 루프
# =====================================================================
def get_os_input_state():
    caps_lock, ime_hangul = 0.0, 0.0
    if platform.system() == 'Windows':
        try:
            caps_lock = 1.0 if ctypes.windll.user32.GetKeyState(0x14) & 0x0001 else 0.0
            ime_hangul = 1.0 if ctypes.windll.user32.GetKeyState(0x15) & 0x0001 else 0.0
        except: pass
    return caps_lock, ime_hangul

def get_vk_from_key(key):
    vk = getattr(key, 'vk', None)
    if vk is None and hasattr(key, 'value'): vk = key.value.vk
    return vk

def on_press(key):
    global active, simulating
    vk = get_vk_from_key(key)
    if vk is not None:
        with kb_lock:
            currently_pressed_vks.add(vk)
          
    if key == Key.caps_lock:
        active = not active
        if active:
            if pause_timer: pause_timer.cancel()
            env.sync_after_human(0.0, time.time())
        else:
            bot.save_model()
        safe_update_dot()
        return

    if key == Key.pause:
        bot.save_model()
        root.after(0, root.destroy)
        return

    if not simulating:
        on_human_input()

def on_release(key):
    vk = get_vk_from_key(key)
    if vk is not None:
        with kb_lock:
            currently_pressed_vks.discard(vk)

def on_move(x, y):
    global last_mouse_x, last_mouse_y, mouse_accum_dx, mouse_accum_dy
    with mouse_lock:
        if last_mouse_x is not None and last_mouse_y is not None:
            mouse_accum_dx += (x - last_mouse_x)
            mouse_accum_dy += (y - last_mouse_y)
        last_mouse_x, last_mouse_y = x, y

def on_click(x, y, button, pressed):
    global mouse_clicks, simulating
    if button == mouse.Button.left: mouse_clicks['left'] = pressed
    elif button == mouse.Button.right: mouse_clicks['right'] = pressed
    if pressed and not simulating: 
        on_human_input()

def time_series_observer_loop():
    global mouse_accum_dx, mouse_accum_dy, SCREEN_WIDTH, SCREEN_HEIGHT
      
    last_tick = time.perf_counter()
    while True:
        current_tick = time.perf_counter()
        actual_dt = max(current_tick - last_tick, 0.001) 
        last_tick = current_tick
          
        kb_vector = [0.0] * KEYBOARD_DIM
        with kb_lock:
            vks_snapshot = list(currently_pressed_vks)
            
        for vk in vks_snapshot:
            if vk in TRACKED_VK_CODES:
                kb_vector[TRACKED_VK_CODES.index(vk)] = 1.0
                  
        with mouse_lock:
            raw_dx, raw_dy = mouse_accum_dx, mouse_accum_dy
            mouse_accum_dx, mouse_accum_dy = 0.0, 0.0
              
        vel_x = math.tanh((raw_dx / max(1, SCREEN_WIDTH)) / actual_dt)
        vel_y = math.tanh((raw_dy / max(1, SCREEN_HEIGHT)) / actual_dt)
        l_click = 1.0 if mouse_clicks['left'] else 0.0
        r_click = 1.0 if mouse_clicks['right'] else 0.0
        mouse_vector = [vel_x, vel_y, l_click, r_click]
          
        caps, ime = get_os_input_state()
        time_vector = kb_vector + mouse_vector + [caps, ime]
        bot.time_series_buffer.append(time_vector)
          
        process_time = time.perf_counter() - current_tick
        time.sleep(max(0.0, TICK_RATE - process_time))


# =====================================================================
# 6. 제어 루프 및 통제권 상실 페널티 시스템
# =====================================================================
env = GameEnv()
bot = DualStreamOnlineAgent(env)
active = False
simulating = False
pause_timer = None

def resume_bot():
    global active
    env.sync_after_human(0.0, time.time())
    active = True
    safe_update_dot()

def on_human_input():
    global active, pause_timer, simulating
    if simulating:
        return
        
    if active:
        with env.lock:
            env.state.score -= 20.0  
            env.state.risk_score += 69.0
            env.state.last_reason = 'Penalty: Human Intervention'
            
        active = False
        safe_update_dot()
        
    if pause_timer: pause_timer.cancel()
    pause_timer = threading.Timer(4.0, resume_bot)
    pause_timer.daemon = True
    pause_timer.start()

def main_loop():
    last_state = None
    last_time_series = None
    last_action = None
    last_score = 0.0
    
    while True:
        if not root.winfo_exists(): break
        now = time.time()
        
        current_state = env.get_state_vector()
        current_time_series = bot.get_current_time_series_tensor()
        
        chosen_action = bot.choose_action(current_state, current_time_series)
        
        if active:
            env.tick(now)
            if env.state.post_delay_until <= now:
                env.execute_action_internally(ACTIONS[chosen_action], now)
        
        if last_state is not None:
            with env.lock:
                current_val = env.state.score - (env.state.risk_score * 0.5)
                
            reward = current_val - last_score
            reward = max(-10.0, min(10.0, reward))
            
            bot.online_learn(last_state, last_time_series, last_action, reward, current_state, current_time_series)
        
        last_state = current_state
        last_time_series = current_time_series
        last_action = chosen_action
        with env.lock:
            last_score = env.state.score - (env.state.risk_score * 0.5)
        
        time.sleep(0.05)


# =====================================================================
# UI Overlay 및 실행
# =====================================================================
root = tk.Tk()
root.overrideredirect(True)
root.attributes('-topmost', True)
try: root.attributes('-transparentcolor', 'black')
except: pass
root.geometry(f"28x28+{root.winfo_screenwidth() - 44}+15")
root.configure(bg='black')

SCREEN_WIDTH = root.winfo_screenwidth()
SCREEN_HEIGHT = root.winfo_screenheight()

canvas = tk.Canvas(root, width=28, height=28, bg='black', highlightthickness=0)
canvas.pack()
dot = canvas.create_oval(4, 4, 24, 24, fill='red', outline='')

def update_dot():
    if root.winfo_exists():
        canvas.itemconfig(dot, fill='#00FF00' if active else '#FF0000')

def safe_update_dot():
    root.after(0, update_dot)

def print_status_loop():
    while True:
        if not root.winfo_exists(): break
        print(f"Hybrid AGI Online | Active: {active} | Score: {env.state.score:07.1f} | Eps: {bot.epsilon:.3f} | Rsn: {env.state.last_reason:30s}", end='\r')
        time.sleep(0.12)

threading.Thread(target=main_loop, daemon=True).start()
threading.Thread(target=print_status_loop, daemon=True).start()
threading.Thread(target=time_series_observer_loop, daemon=True).start()

kb_listener = keyboard.Listener(on_press=on_press, on_release=on_release)
mouse_listener = mouse.Listener(on_click=on_click, on_move=on_move)
kb_listener.start()
mouse_listener.start()

root.mainloop()