package com.fight_the_beast.main.database;

import java.io.File;
import java.sql.*;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;

public class DatabaseManager {
    private static Connection connection;
    public static void init() {
        File file = new File("config/fight_the_beast");
        if (!file.exists()) {
            file.mkdirs();
        }




        try{
            Class.forName("org.sqlite.JDBC");

            connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");// -FR- initialise la bdd dans le fichier config/fight_the_beast/db

            Statement stmt = connection.createStatement();


            stmt.executeUpdate("""
            CREATE TABLE IF NOT EXISTS version (
                id integer PRIMARY KEY AUTOINCREMENT,
                version text NOT NULL,
                author text NOT NULL,
                playernameowner text NULL);
            CREATE TABLE IF NOT EXISTS players (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ftb_uuid TEXT unique NOT NULL,-- -FR- chaine de carractère unique aléatoire de 15 carractère 
                uuid TEXT unique NOT NULL,
                name TEXT unique NOT NULL,
                level integer DEFAULT 0,
                class_id INTEGER NULL DEFAULT NULL,
                date_register TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL
                );
            CREATE TABLE IF NOT EXISTS class (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT unique,
                category TEXT,
                rarity TEXT,
                applicantNumber INT DEFAULT 0);-- -FR- nombre de personne ayant cette classe
            INSERT OR IGNORE INTO version (id, version, author, playernameowner) VALUES (99, '1.0.0', 'faeity', 'faeity_off');
            INSERT OR IGNORE INTO class (name, category, rarity) VALUES ('guerrier', 'fighter', 'common');
            INSERT OR IGNORE INTO class (name, category, rarity) VALUES ('tank', 'fighter', 'common');
            INSERT OR IGNORE INTO class (name, category, rarity) VALUES ('assasin', 'fighter', 'common');
            """);
            stmt.close();
            connection.close();} catch (Exception e) {
            throw new RuntimeException(e);
        }
    }
    public static void player_add_at_first_login(String uuid,String name)
    {
        try{
            Random random = new Random();
            StringBuilder sb = new StringBuilder();

            for (int i = 0; i < 15; i++) {
                sb.append(random.nextInt(10)); // 0-9
            }
            String ftb_uuid = sb.toString();


            Class.forName("org.sqlite.JDBC");

            connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");// -FR- initialise la bdd dans le fichier config/fight_the_beast/db

            String sql = "INSERT OR IGNORE INTO players (ftb_uuid, uuid, name) VALUES (?, ?, ?);";

            PreparedStatement stmt = connection.prepareStatement(sql);
            stmt.setString(1, ftb_uuid);
            stmt.setString(2, uuid);
            stmt.setString(3, name);

            stmt.executeUpdate();
            stmt.close();
            connection.close();} catch (Exception e) {
            throw new RuntimeException(e);
        }



    }
    public static List<String> get_all_classes_by_rarities(String rarete)
    {
        List<String> classes = new ArrayList<>();
        try{
            Class.forName("org.sqlite.JDBC");

            connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");// -FR- initialise la bdd dans le fichier config/fight_the_beast/db

            String sql = "SELECT name FROM class WHERE rarity = ?;";
            PreparedStatement stmt = connection.prepareStatement(sql);
            stmt.setString(1, rarete);

            ResultSet rs =  stmt.executeQuery();

            while (rs.next()) {
                classes.add(rs.getString("name"));
            }

            rs.close();
            stmt.close();
            connection.close();}catch (Exception e) {
            throw new RuntimeException(e);
        }
        return classes;
    }
    public static boolean get_player_classes_by_player_uuid_boolean(String uuid)
    {
        boolean value;
        try{
            Class.forName("org.sqlite.JDBC");connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");

            String sql = "SELECT class_id FROM players WHERE uuid = ?;";
            PreparedStatement stmt = connection.prepareStatement(sql);
            stmt.setString(1, uuid);
            value = Boolean.valueOf(stmt.executeQuery().getBoolean("class_id"));
            connection.close();
            }catch (Exception e) {
            throw new RuntimeException(e);
        }
        return value;
    }

    public static void update_player_class_by_ftbuuid(String uuid, String class_name) {
        if (!get_player_classes_by_player_uuid_boolean(uuid)) {


            try {
                String class_Id = String.valueOf(get_classesid_by_name(class_name));
                Class.forName("org.sqlite.JDBC");

                connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");// -FR- initialise la bdd dans le fichier config/fight_the_beast/db

                String sql = "UPDATE players SET class_id=? WHERE uuid=?;";

                PreparedStatement stmt = connection.prepareStatement(sql);
                stmt.setString(1, class_Id);
                stmt.setString(2, uuid);


                stmt.executeUpdate();
                stmt.close();
                connection.close();
            } catch (Exception e) {
                throw new RuntimeException(e);
            }
        }
    }
    public static int get_classesid_by_name(String class_name)
    {
        int result;
        try{
            Class.forName("org.sqlite.JDBC");connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");

            String sql = "SELECT id FROM class WHERE name = ?;";
            PreparedStatement stmt = connection.prepareStatement(sql);
            stmt.setString(1, class_name);

            result = stmt.executeQuery().getInt("id");

            stmt.close();
            connection.close();


        }catch (Exception e) {
            throw new RuntimeException(e);
        }
        return result;
    }
    public static boolean get_player_exists_by_uuid(String uuid)
    {
        boolean result;
        try{
            Class.forName("org.sqlite.JDBC");connection = DriverManager.getConnection("jdbc:sqlite:config/fight_the_beast/fight_the_beast.db");

            String sql = "SELECT name FROM players WHERE uuid = ?;";
            PreparedStatement stmt = connection.prepareStatement(sql);
            stmt.setString(1, uuid);
            boolean out = Boolean.valueOf(stmt.executeQuery().next());
            if (out==true) {result = true;} else {result = false;}

            connection.close();
        }catch (Exception e) {
            throw new RuntimeException(e);
        }
        return result;
    }
}