// A minimal BD-J menu for Flick's generated test disc. It draws two
// buttons, Play and Extras, on the HAVi scene over the menu playlist, and
// moves between them with the arrow keys or the pointer. Return or a click
// hides the menu and plays the chosen playlist; when that ends, the menu
// and its playlist come back.
//
// Compiled by scripts/make-test-bluray.py --bdj against libbluray's Java
// classes (libbluray-j2se-<version>.jar), which provide the Xlet, HAVi,
// JMF, and Blu-ray locator APIs.

import java.awt.Color;
import java.awt.Container;
import java.awt.Font;
import java.awt.Graphics;
import java.awt.event.KeyEvent;
import java.awt.event.KeyListener;
import java.awt.event.MouseEvent;
import java.awt.event.MouseListener;
import java.awt.event.MouseMotionListener;
import javax.media.ControllerEvent;
import javax.media.ControllerListener;
import javax.media.EndOfMediaEvent;
import javax.media.Manager;
import javax.media.Player;
import javax.tv.xlet.Xlet;
import javax.tv.xlet.XletContext;
import org.bluray.net.BDLocator;
import org.davic.media.MediaLocator;
import org.havi.ui.HScene;
import org.havi.ui.HSceneFactory;

public class FlickMenu implements Xlet, KeyListener, MouseListener, MouseMotionListener,
        ControllerListener {
    // The buttons, in 1920 x 1080 plane pixels, and the playlists they play.
    static final int[][] BUTTONS = {{360, 640, 520, 160}, {1040, 640, 520, 160}};
    static final String[] LABELS = {"Play", "Extras"};
    static final int[] PLAYLISTS = {1, 2};
    // Opaque fills a test can tell apart: the selected button is yellow
    // and the other grey, on a translucent dark blue panel.
    static final Color PANEL = new Color(16, 24, 64, 200);
    static final Color NORMAL = new Color(150, 160, 175);
    static final Color SELECTED = new Color(255, 202, 24);

    private HScene scene;
    private Player player;
    private int selected = 0;
    private boolean showing = true;

    private final Container menu = new Container() {
        public void paint(Graphics g) {
            if (!showing) {
                return;
            }
            g.setColor(PANEL);
            g.fillRect(240, 200, 1440, 680);
            for (int i = 0; i < BUTTONS.length; i++) {
                int[] b = BUTTONS[i];
                g.setColor(i == selected ? SELECTED : NORMAL);
                g.fillRect(b[0], b[1], b[2], b[3]);
            }
            // Text needs a font libbluray can load: the disc ships none, so
            // it uses the system's through fontconfig, which some builds of
            // libbluray lack. The buttons work without their labels.
            try {
                g.setColor(Color.white);
                g.setFont(new Font("SansSerif", Font.BOLD, 72));
                g.drawString("Flick BD-J menu", 640, 380);
                g.setFont(new Font("SansSerif", Font.PLAIN, 56));
                g.setColor(Color.black);
                for (int i = 0; i < BUTTONS.length; i++) {
                    g.drawString(LABELS[i], BUTTONS[i][0] + 150, BUTTONS[i][1] + 100);
                }
            } catch (Throwable e) {
                System.err.println("FlickMenu: no font for the labels: " + e);
            }
        }
    };

    public void initXlet(XletContext context) {
    }

    public void startXlet() {
        scene = HSceneFactory.getInstance().getDefaultHScene();
        scene.setBounds(0, 0, 1920, 1080);
        menu.setBounds(0, 0, 1920, 1080);
        scene.add(menu);
        // libbluray posts keys and the pointer to the focused scene.
        scene.addKeyListener(this);
        scene.addMouseListener(this);
        scene.addMouseMotionListener(this);
        scene.validate();
        scene.setVisible(true);
        scene.requestFocus();
        // libbluray's scene draws nothing until something asks it to.
        menu.repaint();
        play(0);
    }

    public void pauseXlet() {
    }

    public void destroyXlet(boolean unconditional) {
        close();
        if (scene != null) {
            scene.setVisible(false);
            HSceneFactory.getInstance().dispose(scene);
            scene = null;
        }
    }

    private void close() {
        if (player != null) {
            player.removeControllerListener(this);
            player.stop();
            player.close();
            player = null;
        }
    }

    private void play(int playlist) {
        close();
        try {
            String name = "0000" + playlist;
            player = Manager.createPlayer(
                    new MediaLocator(new BDLocator("bd://PLAYLIST:" + name.substring(name.length() - 5))));
            player.addControllerListener(this);
            player.start();
        } catch (Exception e) {
            System.err.println("FlickMenu: " + e);
        }
    }

    private void select(int index) {
        if (showing && index != selected) {
            selected = index;
            menu.repaint();
        }
    }

    private void activate() {
        if (!showing) {
            return;
        }
        showing = false;
        menu.repaint();
        play(PLAYLISTS[selected]);
    }

    private int buttonAt(int x, int y) {
        for (int i = 0; i < BUTTONS.length; i++) {
            int[] b = BUTTONS[i];
            if (x >= b[0] && x < b[0] + b[2] && y >= b[1] && y < b[1] + b[3]) {
                return i;
            }
        }
        return -1;
    }

    public void keyPressed(KeyEvent e) {
        switch (e.getKeyCode()) {
            case KeyEvent.VK_LEFT:
            case KeyEvent.VK_UP:
                select(0);
                break;
            case KeyEvent.VK_RIGHT:
            case KeyEvent.VK_DOWN:
                select(1);
                break;
            case KeyEvent.VK_ENTER:
                activate();
                break;
            default:
                break;
        }
    }

    public void keyReleased(KeyEvent e) {
    }

    public void keyTyped(KeyEvent e) {
    }

    public void mouseMoved(MouseEvent e) {
        int index = buttonAt(e.getX(), e.getY());
        if (index >= 0) {
            select(index);
        }
    }

    public void mouseDragged(MouseEvent e) {
    }

    public void mouseClicked(MouseEvent e) {
        int index = buttonAt(e.getX(), e.getY());
        if (index >= 0) {
            select(index);
            activate();
        }
    }

    public void mousePressed(MouseEvent e) {
    }

    public void mouseReleased(MouseEvent e) {
    }

    public void mouseEntered(MouseEvent e) {
    }

    public void mouseExited(MouseEvent e) {
    }

    public void controllerUpdate(ControllerEvent event) {
        // A title ended: show the menu over its playlist again.
        if (event instanceof EndOfMediaEvent && !showing) {
            showing = true;
            menu.repaint();
            play(0);
        }
    }
}
