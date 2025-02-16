
use macroquad::{
    color::WHITE,
    math::Vec2,
    miniquad::TextureParams,
    prelude::animation,
    texture::{draw_texture_ex, load_texture, DrawTextureParams, Texture2D},
    window::{screen_height, screen_width},
};

const SKY_PATH: &str = "sprite/sky.png";
const GROUND_PATH: &str = "sprite/ground.png";

// --- Constantes para o Céu ---
// Parâmetros de desenho do céu (equivalentes a sky_x_size_p e sky_y_size_p no main)
const SKY_WIDTH_P_PARAM: f32 = 1.0;
const SKY_HEIGHT_P_PARAM: f32 = 0.96;
// Posição de desenho do céu (equivalentes a 0.0 e -0.03 no main)
const SKY_WIDTH_P_POSITION: f32 = 0.0;
const SKY_HEIGHT_P_POSITION: f32 = -0.03; // será multiplicado por screen_height()

// --- Constantes para o Chão ---
// Parâmetros de desenho do chão (equivalentes a ground_x_param_p e ground_y_param_p no main)
const GROUND_WIDTH_P_PARAM: f32 = 0.15;
const GROUND_HEIGHT_P_PARAM: f32 = 0.45;
// Posição de desenho do chão (equivalentes a ground_x_position_p e ground_y_position_p no main)
const GROUND_WIDTH_P_POSITION: f32 = 0.0; // posição inicial horizontal
const GROUND_HEIGHT_P_POSITION: f32 = 0.75; // multiplicado por screen_height()



pub struct Cenario {
    sky_sprite: Texture2D,
    ground_sprite: Texture2D,
}

impl Cenario {
    pub async fn new() -> Self {
        let sky_sprite = load_texture(SKY_PATH).await.unwrap();
        let ground_sprite = load_texture(GROUND_PATH).await.unwrap();
        Cenario {
            sky_sprite,
            ground_sprite,
        }
    }
    pub fn draw(&self) -> () {
        // Parâmetros de desenho do céu
        let sky_param = DrawTextureParams {
            dest_size: Some(Vec2::new(
                screen_width() * SKY_WIDTH_P_PARAM,
                screen_height() * SKY_HEIGHT_P_PARAM,
            )),
            ..Default::default()
        };
        // Parâmetros de desenho do chão
        let ground_param = DrawTextureParams {
            dest_size: Some(Vec2::new(
                screen_width() * GROUND_WIDTH_P_PARAM,
                screen_height() * GROUND_HEIGHT_P_PARAM,
            )),
            ..Default::default()
        };

        // Desenha o céu
        draw_texture_ex(
            &self.sky_sprite,
            SKY_WIDTH_P_POSITION,
            SKY_HEIGHT_P_POSITION * screen_height(),
            WHITE,
            sky_param.clone(),
        );

        // Calcula quantos sprites do chão são necessários para cobrir a tela
        let num_ground_sprites = (1.0 / GROUND_WIDTH_P_PARAM).ceil() as i32;
        let mut local_ground_x_position = GROUND_WIDTH_P_POSITION;
        for _ in 0..num_ground_sprites {
            draw_texture_ex(
                &self.ground_sprite,
                local_ground_x_position * screen_width(),
                GROUND_HEIGHT_P_POSITION * screen_height(),
                WHITE,
                ground_param.clone(),
            );
            local_ground_x_position += GROUND_WIDTH_P_PARAM;
        }
    }
}
