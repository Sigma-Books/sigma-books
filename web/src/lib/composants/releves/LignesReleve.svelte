<!--
	Lignes d'un import de relevé et propositions de brouillon.

	Une ligne de relevé n'est JAMAIS une écriture : « Proposer des brouillons » demande au serveur de créer
	des brouillons (jamais validés), avec le relevé comme pièce principale ; la contrepartie vient de la
	première règle qui correspond, sinon du compte d'attente désigné (statut « à justifier »). L'interface
	propose, le serveur écrit dans le brouillard, l'humain valide dans le brouillard.

	Statut d'une ligne : à proposer, brouillon proposé, comptabilisée, à justifier. Colonnes : date, libellé,
	montant, solde, statut, comme l'origine de relevé de Tryton (`account_statement/view/statement_origin_form.xml:10-35` :
	date, montant, description) et la liste de relevés d'Odoo (`account/views/account_bank_statement_views.xml:10-16`).
	Le reliquat (`pending_amount`) n'a pas de colonne ici : une ligne importée n'a pas de montant restant à affecter
	avant son pointage (voir le rapprochement).
	Tryton interdit de comptabiliser tant qu'un reliquat reste (ADR 0034 point 5) : Sigma laisse la ligne « à
	justifier » sans bloquer (choix Sigma). Les textes du fichier sont affichés comme texte.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		listerLignesReleve,
		proposerBrouillons,
		type ImportReleve,
		type LigneReleve,
		type PropositionsCreees
	} from '#lib/api/releves.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import type { Regional } from '#lib/regional.ts';
	import { basculer } from '#lib/lettrage.ts';
	import { fusionnerLignesReleve, lignesAProposer } from '#lib/releves.ts';
	import { libelleStatutLigne, messageAlerteLigne, messageIgnoree } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import { tick, untrack } from 'svelte';
	import TexteReleve from './TexteReleve.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		importe: ImportReleve;
		/** Première page, déjà lue par le chargement de la page. */
		lignes: readonly LigneReleve[];
		suivant: number | null;
		regional: Regional;
		peutProposer: boolean;
		/** Appelé après une proposition : la page relit. */
		onmaj: () => void;
	}

	let { cabinet, dossier, importe, lignes, suivant, regional, peutProposer, onmaj }: Props =
		$props();

	// Composant recréé pour chaque import (`{#key}` de la page).
	// svelte-ignore state_referenced_locally
	let lues = $state<LigneReleve[]>([...lignes]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<number | null>(suivant);
	let selection = $state<Set<string>>(new Set());

	// Les lignes sont relues par la page après une mutation faite ailleurs (une proposition de prélèvement
	// change leur statut) : l'état copié suit les nouvelles données.
	$effect(() => {
		lues = [...lignes];
		curseur = suivant;
		const actuelle = untrack(() => selection);
		const restantes = lignes.filter((l) => l.statut === 'a_proposer' && actuelle.has(l.id));
		selection = new Set(restantes.map((l) => l.id));
	});
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let erreurLecture = $state<ErreurApi | null>(null);
	let resultat = $state<PropositionsCreees | null>(null);
	let zone = $state<HTMLElement>();

	const aProposer = $derived(lignesAProposer(lues));
	const lienBrouillon = (id: string) =>
		resolve(`brouillard/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${id}`);

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		erreurLecture = null;
		try {
			const page = await listerLignesReleve(api, cabinet, dossier, importe.id, curseur);
			lues = fusionnerLignesReleve(lues, page.lignes);
			curseur = page.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		} finally {
			enCours = false;
		}
	}

	/** Relit la première page jusqu'à la longueur déjà lue : statuts et propositions viennent du serveur. */
	async function relire(): Promise<void> {
		erreurLecture = null;
		try {
			let page = await listerLignesReleve(api, cabinet, dossier, importe.id);
			let toutes = page.lignes;
			while (page.suivant !== null && toutes.length < lues.length) {
				page = await listerLignesReleve(api, cabinet, dossier, importe.id, page.suivant);
				toutes = [...toutes, ...page.lignes];
			}
			lues = toutes;
			curseur = page.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		}
	}

	async function proposer(choisies?: string[]): Promise<void> {
		erreur = null;
		resultat = null;
		if (enCours) return;
		enCours = true;
		try {
			resultat = await proposerBrouillons(api, cabinet, dossier, importe.id, choisies);
			selection = new Set();
			await relire();
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	const motifIgnore = messageIgnoree;
	const rangDe = (id: string) => lues.find((l) => l.id === id)?.ligne;
</script>

<section aria-labelledby="titre-lignes-releve">
	<h2 id="titre-lignes-releve">Lignes de l’import n° {importe.rang}</h2>
	<p class="aide">
		{importe.lignes_importees} ligne(s) importée(s), {importe.lignes_ignorees} ignorée(s) comme doublons.
		Une ligne de relevé n’est jamais une écriture : proposer des brouillons les crée dans le brouillard,
		où un humain les valide.
	</p>

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<MessageMetier {erreur} contexte="Aucun brouillon n’a été proposé." />
			{#if (erreur.detail?.ignorees ?? []).length > 0}
				<ul>
					{#each erreur.detail?.ignorees ?? [] as i (`${i.ligne}:${i.code}`)}
						<li>
							Ligne {typeof i.ligne === 'number' ? i.ligne : (rangDe(i.ligne) ?? '?')} : {motifIgnore(
								i.code
							)}
						</li>
					{/each}
				</ul>
			{/if}
			{#if erreur.detail?.motif === 'releve_compte_attente_non_designe'}
				<p>
					<a href={resolve(`releves/?cabinet=${cabinet}&dossier=${dossier}#titre-regles`)}>
						Désigner le compte d’attente
					</a>
				</p>
			{/if}
		{/if}
		{#if erreurLecture}
			<MessageMetier erreur={erreurLecture} contexte="Les lignes n’ont pas pu être lues." />
		{/if}
		{#if resultat}
			<div class="message message-succes" role="status">
				<p>
					{resultat.propositions.length} brouillon(s) proposé(s) dans le brouillard (jamais validés).
					{resultat.ignorees.length > 0 ? `${resultat.ignorees.length} ligne(s) ignorée(s) :` : ''}
				</p>
				<ul>
					{#each resultat.propositions as p (p.brouillon)}
						<li>
							Ligne {p.ligne} → compte <span class="mono">{p.compte}</span>
							{p.nature === 'attente' ? '(à justifier)' : ''}
							<a href={lienBrouillon(p.brouillon)}>Ouvrir le brouillon</a>
						</li>
					{/each}
					{#each resultat.ignorees as i (i.ligne_releve)}
						<li>Ligne {i.ligne} ignorée : {motifIgnore(i.code)}</li>
					{/each}
				</ul>
			</div>
			{#each resultat.avertissements as a (`${a.ligne_releve}:${a.champ}:${a.code}`)}
				<div class="message message-avertissement" role="status">
					<p>Ligne {rangDe(a.ligne_releve) ?? '?'} : {messageAlerteLigne(a.code)}</p>
				</div>
			{/each}
		{/if}
	</div>

	{#if peutProposer}
		<div class="barre-actions">
			<button
				type="button"
				class="bouton"
				disabled={enCours || aProposer.length === 0}
				onclick={() => proposer()}
			>
				Proposer des brouillons pour les lignes à proposer
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours || selection.size === 0}
				onclick={() => proposer([...selection])}
			>
				Proposer pour les {selection.size} ligne(s) choisie(s)
			</button>
		</div>
	{/if}

	<div class="defilement" role="region" aria-label="Lignes du relevé importé">
		<table class="table-edition">
			<caption>Lignes du relevé ({regional.devise}) : positif = entrée d’argent</caption>
			<thead>
				<tr>
					{#if peutProposer}<th scope="col"><span class="sr-only">Choisir</span></th>{/if}
					<th scope="col">Ligne</th>
					<th scope="col">Date</th>
					<th scope="col">Libellé</th>
					<th scope="col">Référence</th>
					<th scope="col" class="num">Montant</th>
					<th scope="col" class="num">Solde</th>
					<th scope="col">Statut</th>
				</tr>
			</thead>
			<tbody>
				{#each lues as l (l.id)}
					<tr>
						{#if peutProposer}
							<td>
								<input
									type="checkbox"
									aria-label={`Choisir la ligne ${l.ligne}`}
									checked={selection.has(l.id)}
									disabled={l.statut !== 'a_proposer'}
									onchange={() => (selection = basculer(selection, l.id))}
								/>
							</td>
						{/if}
						<td>{l.ligne}{l.confirmee ? ' (confirmée)' : ''}</td>
						<td>{afficherDate(l.date, regional)}</td>
						<td><TexteReleve texte={l.libelle} alertes={l.alertes} champ="libelle" /></td>
						<td><TexteReleve texte={l.reference} alertes={l.alertes} champ="reference" /></td>
						<td class="num">{afficherMontant(l.montant, regional)}</td>
						<td class="num">{l.solde === null ? '—' : afficherMontant(l.solde, regional)}</td>
						<td>
							{libelleStatutLigne(l.statut)}
							{#if l.proposition !== null}
								<a href={lienBrouillon(l.proposition.brouillon)}>Brouillon</a>
							{/if}
						</td>
					</tr>
				{:else}
					<tr><td colspan={peutProposer ? 8 : 7}>Aucune ligne dans cet import.</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
	{#if curseur !== null}
		<p>
			<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
				Charger la suite des lignes
			</button>
		</p>
	{/if}
</section>
